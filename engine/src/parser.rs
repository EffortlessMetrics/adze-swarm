//! The parser, as in Tree-sitter's `parser.c`.

use crate::abi::*;
use crate::arena::{Arena, SharedArena};
use crate::changed_ranges::{included_range_differences, ranges_intersect};
use crate::flat::{Action, Fragile, action_of, new_parent};
use crate::language::{Lang, TableEntry};
use crate::length::Length;
use crate::lexer::Lexer;
use crate::memo::{self, Memo, Probe};
use crate::reuse::ReusableNode;
use crate::stack::{ERROR_STATE, Entry, Stack, Version};
use crate::subtree::*;
use crate::tables::Tables;
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};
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

/// So often a parse begins again before it does without stretches.
const MAX_RESTARTS: usize = 8;

/// How a parse after an edit takes over whole stretches of a repetition.
///
/// C does not, because it calls all repetitions fragile: one edit in a list
/// makes it shift every element behind it again.
#[derive(Default)]
pub(crate) struct Lists {
    is_on: bool,
    /// Where the last node on the stack ends, but for extras, if it is a
    /// stretch. C would have only its last element there.
    end_on_top: Option<u32>,
    /// What comes next depends on that, so parse again and have the last element
    /// on its own there.
    must_restart: bool,
    /// Where no stretch may end.
    forbidden_ends: Vec<u32>,
    /// Nodes of the old tree that contain mistakes, and where they begin. C keeps
    /// them. What a parse from the start makes of them can depend on the text
    /// before them, so they are parsed again.
    with_mistakes: Vec<(u32, Subtree)>,
    /// One of those became another tree, so keep them all as C does.
    keep_mistakes: bool,
}

/// The state of a version, and the one in which to read its next token.
struct States {
    state: TSStateId,
    lex_state: TSStateId,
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
    lists: Lists,
    /// See [`ts_parser_set_exact_reuse`].
    exact_reuse: bool,

    /// The state of the external scanner, if there is a scanner.
    scanner: Option<*mut c_void>,
    scanner_buffer: Box<[u8; TREE_SITTER_SERIALIZATION_BUFFER_SIZE]>,
    accept_count: usize,
    operation_count: u32,
    old_tree: Subtree,
    included_range_differences: Vec<TSRange>,
    included_range_difference_index: usize,
    pub(crate) options: TSParseOptions,
    parse_state: TSParseState,
    /// The nodes that are still to balance.
    balance_stack: Vec<Subtree>,
    /// Scratch space for a reduction.
    entries: Vec<Entry>,
    canceled_balancing: bool,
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
            lists: Lists::default(),
            exact_reuse: false,

            scanner: None,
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
        if self.lists.end_on_top.is_some() {
            self.lists.must_restart = true;
            return false;
        }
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
        let is_list_on = self.lists.is_on && self.stack.version_count() == 1;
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
    fn deserialize_scanner(&mut self, language: &Tables, token: Subtree) {
        let Some(deserialize) = language.external_scanner().deserialize else {
            return;
        };
        let bytes = token.scanner_state().map(ScannerState::bytes);
        let (data, length) = bytes.map_or((null(), 0), |bytes| (bytes.as_ptr(), bytes.len()));
        // SAFETY: the bytes come from `serialize` of the same scanner.
        unsafe { deserialize(self.scanner_payload(), data.cast(), length as u32) };
    }

    /// `ts_parser__external_scanner_scan`.
    fn scan(&mut self, language: &Tables, external_lex_state: u16) -> bool {
        let Some(scan) = language.external_scanner().scan else {
            return false;
        };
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
                if found {
                    let length = self.serialize_scanner(language);
                    let old = external_token.scanner_state().map(ScannerState::bytes);
                    let changed =
                        !is_same_state(old.unwrap_or_default(), &self.scanner_buffer[..length]);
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
                            // Another parse state could take it.
                            probe = None;
                        }
                    }
                    if found {
                        external = Some((length, changed));
                        break;
                    }
                }
                if !error_mode && !called_get_column && !has_pure_scanner {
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
            let found = self.call_lexer(language.lex_fn(), mode.lex_state);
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
                called_get_column,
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

    fn call_lexer(&mut self, function: Option<LexFn>, state: u16) -> bool {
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
        self.memo.insert(probe, reach, template, keyword);
    }

    fn new_token(
        &mut self,
        language: &Tables,
        parse_state: TSStateId,
        start_position: Length,
        lookahead_end: u32,
        depends_on_column: bool,
        external: Option<(usize, bool)>,
    ) -> Subtree {
        let (start, end) = (self.lexer.token_start(), self.lexer.token_end());
        let mut symbol = self.lexer.data.result_symbol;
        let mut flags = flag::DEPENDS_ON_COLUMN * u16::from(depends_on_column);
        if external.is_some() {
            symbol = self.external_symbol(language);
            flags |= flag::EXTERNAL_TOKENS;
        } else if symbol == language.keyword_capture_token() && symbol != 0 {
            self.lexer.reset(start);
            self.lexer.start();
            if self.call_lexer(language.keyword_lex_fn(), 0) {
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
        let result = Subtree::new_leaf(arena, leaf, language.metadata(symbol));
        if let Some((length, changed)) = external {
            let scanner = ScannerState::new(arena, &self.scanner_buffer[..length]);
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
        if !self.can_differ(tree) {
            return tree.is_fragile();
        }
        // C also asks this of the first and the last child. But if there was only
        // one version before this node, and only one thing to do at its end, all
        // that happened between depends on its own text.
        if tree.child_count() > 0 {
            tree.parse_state() == STATE_NONE || tree.is_rival()
        } else {
            tree.is_fragile()
        }
    }

    /// Whether to parse a node again that C takes over.
    fn can_differ(&self, tree: Subtree) -> bool {
        !self.exact_reuse && (tree.error_cost() == 0 || !self.lists.keep_mistakes)
    }

    /// Remember a node with mistakes if C takes it over.
    fn note_mistakes(&mut self, language: &Tables, state: TSStateId, position: u32, tree: Subtree) {
        if tree.has_changes() || tree.is_error() || tree.is_missing() || tree.is_fragile() {
            return;
        }
        let end = position.wrapping_add(tree.total_bytes());
        let is_inside = (self.lists.with_mistakes.last())
            .is_some_and(|(start, tree)| end <= start.wrapping_add(tree.total_bytes()));
        let entry = language.table_entry(state, tree.leaf_symbol());
        if !is_inside && Self::can_reuse_first_leaf(language, state, tree, entry) {
            self.lists.with_mistakes.push((position, tree));
        }
    }

    /// Whether the nodes of [`Self::note_mistakes`] are in the new tree as they
    /// were, but for parse states.
    fn has_same_mistakes(&self) -> bool {
        let with_mistakes = &self.lists.with_mistakes;
        (with_mistakes.iter()).all(|&(start, tree)| self.finished_tree.contains_like(start, tree))
    }

    /// Whether the next node of the old tree, a part of a repetition, would be
    /// the same in a parse from the start.
    fn can_reuse_list(
        &self,
        language: &Tables,
        state: TSStateId,
        lex_state: TSStateId,
        tree: Subtree,
        entry: TableEntry,
    ) -> bool {
        if tree.has_changes()
            || tree.is_rival()
            || tree.error_cost() > 0
            || tree.repeat_depth() > MAX_LIST_DEPTH
            || entry.count == 0
            || Self::is_empty_rule(language, tree.leaf_symbol())
        {
            return false;
        }
        let end = (self.reusable_node.byte_offset()).wrapping_add(tree.total_bytes());
        if self.lists.forbidden_ends.contains(&end) {
            return false;
        }
        // Before a change, what C does can depend on the last element.
        let next = self.reusable_node.next();
        if !next.is_null() {
            if next.has_changes() || next.is_error() || next.is_missing() {
                return false;
            }
            if next.is_extra() {
                let state = language.next_state(tree.list_state(), tree.symbol());
                let entry = language.table_entry(state, next.leaf_symbol());
                if !Self::can_reuse_first_leaf(language, state, next, entry) {
                    return false;
                }
            }
        }
        if Self::can_reuse_leaf_in(language, lex_state, tree) {
            return true;
        }
        let mut first = tree;
        while first.is_list()
            && let Some(&child) = first.children().first()
        {
            first = child;
        }
        Self::can_reuse_first_leaf(language, state, first, entry)
    }

    /// Whether the first token of a node would be the same if it was read in
    /// this state.
    fn can_reuse_leaf_in(language: &Tables, state: TSStateId, tree: Subtree) -> bool {
        let symbol = tree.leaf_symbol();
        if symbol == language.keyword_capture_token() {
            // It can be a keyword that was no keyword at its place.
            return tree.leaf_parse_state() == state && !first_leaf(tree).is_keyword();
        }
        tree.leaf_parse_state() == state
            || Self::can_reuse_first_leaf(
                language,
                state,
                tree,
                language.table_entry(state, symbol),
            )
    }

    /// The parse state that a token has after a parse from the start. It can be
    /// there from another version already.
    fn fresh_leaf_state(
        &mut self,
        language: &Tables,
        lex_state: TSStateId,
        position: u32,
        last_external_token: Subtree,
    ) -> TSStateId {
        let token = self.token_cache.token;
        if !token.is_null()
            && self.token_cache.byte_index == position
            && (self.token_cache.last_external_token).scanner_state_eq(last_external_token)
            && Self::can_reuse_first_leaf(
                language,
                lex_state,
                token,
                language.table_entry(lex_state, token.symbol()),
            )
        {
            return token.parse_state();
        }
        lex_state
    }

    /// Whether what comes next depends on a node from the old tree.
    pub(crate) fn has_old_node_on_top(&self) -> bool {
        self.lists.end_on_top.is_some() || self.stack.lex_state(0).is_some()
    }

    /// The state in which a parse from the start reads the token behind this
    /// node, which is the next one to shift, if that is not the state of the
    /// version.
    fn lex_state_after(
        &self,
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
            state_after_last_leaf(language, self.stack.state(version), tree)
        } else {
            None
        };
        lex_state.filter(|&state| language.lex_mode(state).lex_state != NO_LEX_STATE)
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
        let States { state, lex_state } = states;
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
                self.reusable_node.advance();
                continue;
            }
            let range_end = if tree.is_eof() {
                end_byte_offset
            } else {
                end_byte_offset.wrapping_add(tree.lookahead_bytes())
            };
            if self.lists.is_on && tree.is_list() {
                *entry = language.table_entry(*state, tree.leaf_symbol());
                if self.can_reuse_list(language, *state, *lex_state, tree, *entry) {
                    let leaf_state =
                        self.fresh_leaf_state(language, *lex_state, position, last_external_token);
                    let arena = self.lexer.hold.get();
                    tree.retain(arena);
                    return tree.with_leaf_state(leaf_state, arena);
                }
            }
            let reason = if tree.has_changes() {
                "has_changes"
            } else if tree.is_error() {
                "is_error"
            } else if tree.is_missing() {
                "is_missing"
            } else if self.is_fragile(tree) {
                "is_fragile"
            } else if self.has_range_difference(byte_offset, range_end) {
                "contains_different_included_range"
            } else if tree.error_cost() > 0 && self.can_differ(tree) {
                "has_mistakes"
            } else {
                ""
            };
            if !reason.is_empty() {
                if !self.exact_reuse && tree.error_cost() > 0 {
                    self.note_mistakes(language, *state, position, tree);
                }
                log!(self, "cant_reuse_node_{reason} tree:{}", name());
                let did_descend = self.reusable_node.descend();
                if !did_descend {
                    self.reusable_node.advance();
                }
                if !did_descend || tree.is_extra() {
                    let did_break_down = self.breakdown_top_of_stack(language, version);
                    if self.lists.must_restart {
                        return Subtree::NULL;
                    }
                    *state = self.stack.state(version);
                    if did_break_down {
                        *lex_state = *state;
                    }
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
            *entry = language.table_entry(*state, leaf_symbol);
            // The token is the same as one that is read now. That can be so
            // when C is not sure.
            let can_reuse_fresh = !self.exact_reuse
                && entry.count > 0
                && tree.error_cost() == 0
                && Self::can_reuse_leaf_in(language, *lex_state, tree);
            if !can_reuse_fresh && !Self::can_reuse_first_leaf(language, *state, tree, *entry) {
                log!(
                    self,
                    "cant_reuse_node symbol:{}, first_leaf_symbol:{}",
                    name(),
                    symbol_name(language, leaf_symbol)
                );
                if tree.is_extra() {
                    // A parse from the start reads this extra before it reduces
                    // the node before it.
                    let did_break_down = self.breakdown_top_of_stack(language, version);
                    *state = self.stack.state(version);
                    if did_break_down {
                        *lex_state = *state;
                    }
                }
                self.reusable_node.advance_past_leaf();
                return Subtree::NULL;
            }
            log!(self, "reuse_node symbol:{}", name());
            tree.retain(self.lexer.hold.get());
            if self.exact_reuse {
                return tree;
            }
            let leaf_state =
                self.fresh_leaf_state(language, *lex_state, position, last_external_token);
            return tree.with_leaf_state(leaf_state, self.lexer.hold.get());
        }
    }

    /// `ts_parser__select_tree`: whether the right one is better.
    fn select_tree(&mut self, language: &Tables, left: Subtree, right: Subtree) -> bool {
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
        let (message, best, other) = match compare(left, right) {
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
    fn select_children(&mut self, language: &Tables, left: Subtree, children: &[Subtree]) -> bool {
        let arena = self.lexer.hold.get();
        let scratch = Subtree::new_node(arena, left.symbol(), children, 0, language.lang());
        let result = self.select_tree(language, left, scratch);
        // SAFETY: the node is new and nobody has it. It did not take over the
        // references to its children.
        unsafe { scratch.free_alone(self.lexer.hold.get()) };
        result
    }

    /// `ts_parser__shift`. Takes over the reference to the lookahead.
    fn shift(&mut self, version: Version, state: TSStateId, lookahead: Subtree, is_extra: bool) {
        let is_leaf = lookahead.child_count() == 0;
        let mut tree = lookahead;
        let arena = self.lexer.hold.get();
        if is_leaf && is_extra != tree.is_extra() {
            // SAFETY: `make_mut` gives the only reference.
            tree = unsafe { tree.make_mut(arena).with_flag(flag::EXTRA, is_extra) };
        }
        let is_rival = self.stack.version_count() > 1;
        if is_rival && !is_leaf && !tree.is_rival() {
            // SAFETY: `make_mut` gives the only reference.
            unsafe {
                tree = tree.make_mut(arena);
                tree.header_mut().flags |= flag::RIVAL;
            }
        }
        self.stack.push(version, tree, !is_leaf, state);
        if is_rival || tree.is_rival() {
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
        let Some(below) = (self.stack).linear_entries(version, count, entries, arena) else {
            return Reduced::NotLinear;
        };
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
            &entries[..end],
            self.stack.place(below),
            fragile,
            lookahead.is_null(),
        );
        let mut lex_state = None;
        if parent.is_extra && !self.exact_reuse {
            lex_state = Some(self.stack.lex_state_below(below)).filter(|&state| state != 0);
            // SAFETY: the node is new, and the lock is held.
            let header = unsafe { parent.tree.header_mut() };
            if let Some(state) = lex_state
                && header.parse_state != STATE_NONE
            {
                // A parse from the start is still in the state behind the last
                // token.
                header.parse_state = state;
            }
        }
        let next_state = parent.state;
        // Extras on top stay on the stack.
        let first = end.saturating_sub(1);
        if end == 0 {
            entries.insert(0, parent);
        } else {
            entries[first] = parent;
        }
        for extra in &mut entries[first + 1..] {
            extra.state = next_state;
        }
        let entries = &entries[first..];
        if !(self.stack).put_node(new_version, below, entries, version, arena) {
            self.stack.set_lex_state(new_version, lex_state);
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
        while index < slice_count {
            let arena = self.lexer.hold.get();
            let original_version = slices[index].version;
            let slice_version = original_version - removed_version_count;
            let is_same_version = |slices: &[crate::stack::Slice], index: usize| {
                (slices.get(index)).is_some_and(|slice| slice.version == original_version)
            };
            let limit = MAX_VERSION_COUNT + MAX_VERSION_COUNT_OVERFLOW + halted_version_count;
            if slice_version > limit {
                self.stack.remove_version(slice_version, arena);
                release_all(&mut slices[index].subtrees, arena);
                removed_version_count += 1;
                index += 1;
                while index < slice_count {
                    log!(self, "aborting reduce with too many versions");
                    if !is_same_version(&slices, index) {
                        break;
                    }
                    release_all(&mut slices[index].subtrees, self.lexer.hold.get());
                    index += 1;
                }
                continue;
            }
            // Extras on top stay on the stack.
            let children = &mut slices[index].subtrees;
            remove_trailing_extras(children, &mut self.trailing_extras);
            let (symbol, production) = (action.symbol, action.production_id);
            let mut parent =
                Subtree::new_node(arena, symbol, children, production, language.lang());
            // Before a token nobody knows, but another version is likely.
            let is_rival = has_competitors
                || (children.first())
                    .is_some_and(|child| child.child_count() == 0 || child.is_rival());
            index += 1;
            // Several ways can lead to the same node. Keep the best one.
            while is_same_version(&slices, index) {
                let children = &mut slices[index].subtrees;
                index += 1;
                remove_trailing_extras(children, &mut self.trailing_extras2);
                let is_better = self.select_children(language, parent, children);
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
            let state = self.stack.state(slice_version);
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
            let Some(index) = trees.iter().rposition(|tree| !tree.is_extra()) else {
                release_all(trees, self.lexer.hold.get());
                continue;
            };
            let arena = self.lexer.hold.get();
            let tree = trees[index];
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
            } else if self.select_tree(language, self.finished_tree, root) {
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
            let missing = Subtree::new_leaf(arena, leaf, language.metadata(symbol));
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
        if let (0, Some(callback)) = (self.operation_count, self.options.progress_callback) {
            self.lexer.hold.unlock();
            // SAFETY: the caller of `ts_parser_parse_with_options` vouches for
            // its function.
            if unsafe { callback(&raw mut self.parse_state) } {
                return Err(Stopped);
            }
        }
        Ok(())
    }

    /// Begin again, and have the last element of a stretch on its own where it
    /// matters.
    fn restart(&mut self) {
        self.lists.must_restart = false;
        self.lists
            .forbidden_ends
            .extend(self.lists.end_on_top.take());
        self.lists.is_on = self.lists.forbidden_ends.len() <= MAX_RESTARTS;
        self.stack.clear(self.lexer.hold.get());
        std::mem::take(&mut self.finished_tree).release(self.lexer.hold.get());
        self.lists.with_mistakes.clear();
        self.set_cached_token(0, Subtree::NULL, Subtree::NULL);
        self.balance_stack.clear();
        self.accept_count = 0;
        self.has_error = false;
        self.reusable_node.reset(self.old_tree);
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
        };
        if allow_node_reuse {
            lookahead = self.reuse_node(
                language,
                version,
                &mut states,
                position,
                last_external_token,
                &mut entry,
            );
        }
        let States { state, lex_state } = states;
        if self.lists.must_restart {
            lookahead.release(self.lexer.hold.get());
            return Err(Stopped);
        }
        let did_reuse = !lookahead.is_null();
        if !did_reuse {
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
        loop {
            if needs_lex {
                needs_lex = false;
                lookahead = self.lex(language, version, lex_state.take().unwrap_or(state));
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
                lookahead.release(self.lexer.hold.get());
                return Err(stopped);
            }
            if let Action::Reduce { action, fragile } = action_of(entry.as_slice())
                && self.can_reduce_linearly()
            {
                self.lists.end_on_top = None;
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
            if self.lists.end_on_top.is_some()
                && entry.count > 1
                && matches!(action_of(entry.as_slice()), Action::Other)
            {
                lookahead.release(self.lexer.hold.get());
                self.lists.must_restart = true;
                return Err(Stopped);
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
                        if !is_extra {
                            self.lists.end_on_top = (self.lists.is_on && lookahead.is_list())
                                .then(|| position.wrapping_add(lookahead.total_bytes()));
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
            let did_break_down = self.breakdown_top_of_stack(language, version);
            if self.lists.must_restart {
                lookahead.release(self.lexer.hold.get());
                return Err(Stopped);
            }
            if did_break_down {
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
            self.balance_stack.clear();
            self.push_to_balance(self.finished_tree);
        }
        while let Some(&tree) = self.balance_stack.last() {
            self.check_progress(None, 1)?;
            if tree.repeat_depth() > 0
                && let (Some(first), Some(last)) = (tree.children().first(), tree.children().last())
            {
                let (first, last) = (first.repeat_depth(), last.repeat_depth());
                let mut count = first.saturating_sub(last) / 2;
                while count > 0 {
                    self.lexer.hold.get();
                    compress(tree, count, language, only_lists);
                    let result = self.check_progress(None, (count >> 4).max(1));
                    count /= 2;
                    if count == 0 || result.is_err() {
                        self.lexer.hold.get();
                        summarize_stale(tree, language, &mut self.balance_stack);
                    }
                    result?;
                }
            }
            self.balance_stack.pop();
            for &child in tree.children() {
                if must_count || child.flags() & flag::UNBALANCED != 0 {
                    self.push_to_balance(child);
                }
            }
        }
        Ok(())
    }

    fn push_to_balance(&mut self, tree: Subtree) {
        if tree.child_count() > 0 && tree.has_one_reference() {
            self.balance_stack.push(tree);
        }
    }

    /// `ts_parser_has_outstanding_parse`.
    fn has_outstanding_parse(&mut self) -> bool {
        self.canceled_balancing
            || !self.scanner_payload().is_null()
            || self.stack.state(0) != 1
            || self.stack.node_count_since_error(0) != 0
    }

    /// `ts_parser_reset`.
    fn reset(&mut self) {
        self.destroy_scanner();
        self.reusable_node.clear();
        self.lists = Lists::default();
        self.lexer.reset(Length::ZERO);
        let arena = self.lexer.hold.get();
        self.stack.clear(arena);
        std::mem::take(&mut self.old_tree).release(arena);
        std::mem::take(&mut self.finished_tree).release(arena);
        self.set_cached_token(0, Subtree::NULL, Subtree::NULL);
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
        self.included_range_differences.clear();
        self.included_range_difference_index = 0;
        self.operation_count = 0;
        if self.has_outstanding_parse() {
            log!(self, "resume_parsing");
        } else {
            self.begin(language, old_tree);
        }
        let mut result = self.run(language);
        while self.lists.must_restart {
            self.restart();
            result = self.run(language);
        }
        if result.is_ok() && !self.has_same_mistakes() {
            // Something looks different now that C would keep. Do as C, and take
            // the first tree only if all looks the same after all.
            let first = std::mem::take(&mut self.finished_tree);
            self.lists.keep_mistakes = true;
            self.restart();
            result = self.run(language);
            while self.lists.must_restart {
                self.restart();
                result = self.run(language);
            }
            let is_like = result.is_ok() && first.is_like(self.finished_tree);
            let arena = self.lexer.hold.get();
            if is_like {
                std::mem::replace(&mut self.finished_tree, first).release(arena);
            } else {
                first.release(arena);
            }
        }
        self.lexer.clear_input();
        self.lexer.hold.unlock();
        let Ok(()) = result else {
            return None;
        };
        log!(self, "done");
        let tree = Box::new(TSTree {
            root: std::mem::take(&mut self.finished_tree),
            language: language.as_ptr(),
            included_ranges: self.lexer.ranges.clone(),
            arena: self.lexer.hold.shared().clone(),
        });
        self.reset();
        Some(tree)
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
        old_tree.root.retain(self.lexer.hold.get());
        self.old_tree = old_tree.root;
        self.included_range_differences =
            included_range_differences(&old_tree.included_ranges, &self.lexer.ranges);
        self.reusable_node.reset(old_tree.root);
        // A logger gets to see what C does.
        self.lists = Lists {
            is_on: !self.exact_reuse
                && self.included_range_differences.is_empty()
                && self.lexer.logger.log.is_none(),
            ..Lists::default()
        };
        log!(self, "parse_after_edit");
        if self.lexer.logger.log.is_some() {
            for index in 0..self.included_range_differences.len() {
                let range = self.included_range_differences[index];
                let (start, end) = (range.start_byte, range.end_byte);
                log!(self, "different_included_range {start} - {end}");
            }
        }
    }

    /// The main loop of `ts_parser_parse`.
    fn run(&mut self, language: &Tables) -> Result<(), Stopped> {
        self.can_remember = self.lexer.is_plain();
        let mut position = 0;
        let mut last_position = 0;
        while !self.canceled_balancing {
            let mut version = 0;
            while version < self.stack.version_count() {
                let allow_node_reuse = self.stack.version_count() == 1;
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
                    if allow_node_reuse && self.can_run_flat() {
                        let pending = self.run_flat(language)?;
                        before = self.stack.position(version).bytes;
                        last_position = last_position.max(before);
                        self.process(language, version, pending)?;
                    } else {
                        self.advance(language, version, allow_node_reuse)?;
                    }
                    // Stop this version when it is further than any other, and
                    // those after the first also when they moved as far.
                    position = self.stack.position(version).bytes;
                    if position > last_position
                        || version > 0 && position == last_position && position > before
                    {
                        last_position = position;
                        break;
                    }
                }
                version += 1;
            }
            let version_count = self.stack.version_count();
            let min_error_cost = self.condense_stack(language);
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

/// `ts_subtree_compress`: make a list that leans to the left less deep.
fn compress(tree: Subtree, count: u32, language: &Tables, only_lists: bool) {
    let symbol = tree.symbol();
    let can_change = |tree: Subtree| {
        tree.child_count() >= 2
            && tree.has_one_reference()
            && tree.symbol() == symbol
            && (!only_lists || tree.children()[0].symbol() == symbol)
    };
    let mut tree = tree;
    for _ in 0..count {
        if !can_change(tree) {
            break;
        }
        let child = tree.children()[0];
        if !can_change(child) {
            break;
        }
        let grandchild = child.children()[0];
        if !can_change(grandchild) {
            break;
        }
        // `child` begins after the first part of `grandchild` then.
        let state = match grandchild.children().last() {
            _ if !child.is_list() || !grandchild.is_list() => STATE_NONE,
            Some(part) if part.child_count() > 0 => part.list_state(),
            _ => language.next_state(grandchild.list_state(), symbol),
        };
        let is_rival = (grandchild.children().last())
            .is_none_or(|part| part.child_count() == 0 || part.is_rival());
        // SAFETY: each of the nodes has one reference, from the node above it,
        // and the caller has the lock. The borrows do not overlap.
        unsafe {
            tree.children_mut()[0] = grandchild;
            if let Some(last) = grandchild.children_mut().last_mut() {
                child.children_mut()[0] = *last;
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
                // Others keep their state, as in C.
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

/// The state behind the last token of a node that the parser put into a stack
/// in `state`.
fn state_after_last_leaf(
    language: &Tables,
    mut state: TSStateId,
    mut tree: Subtree,
) -> Option<TSStateId> {
    loop {
        let children = tree.children();
        let &last = children.last()?;
        let mut before = state;
        for child in children {
            if child.is_error() || child.symbol() == SYM_ERROR_REPEAT {
                return None;
            }
            before = state;
            if !child.is_extra() {
                state = language.next_state(state, child.symbol());
            }
        }
        if last.child_count() == 0 {
            return Some(state);
        }
        if last.is_extra() {
            return None;
        }
        (tree, state) = (last, before);
    }
}

/// Compute the facts of all nodes that [`compress`] changed, from below. C does
/// that after each step for some of them, but only the last result counts. Each
/// changed node is the first or the last child of another one or of `tree`.
fn summarize_stale(tree: Subtree, language: &Tables, stack: &mut Vec<Subtree>) {
    let initial_size = stack.len();
    let is_stale = |tree: &&Subtree| !tree.is_inline() && tree.header().flags & flag::STALE != 0;
    if is_stale(&&tree) {
        stack.push(tree);
    }
    while stack.len() > initial_size {
        let Some(&tree) = stack.last() else { break };
        let children = tree.children();
        let first = children.first().filter(is_stale);
        if let Some(&child) = first.or_else(|| children.last().filter(is_stale)) {
            stack.push(child);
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
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub extern "C" fn ts_parser_new() -> *mut TSParser {
    Box::into_raw(Box::new(TSParser::new()))
}

/// `ts_parser_delete`.
///
/// # Safety
///
/// The parser comes from [`ts_parser_new`] or is null. Nobody uses it again.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_delete(self_: *mut TSParser) {
    if !self_.is_null() {
        // SAFETY: see above.
        let mut parser = unsafe { Box::from_raw(self_) };
        parser.reset();
    }
}

/// Not in Tree-sitter: choose how a parse uses the old tree.
///
/// By default a parse after an edit keeps whole stretches of long lists, and
/// gives each node the parse state that a parse from the start gives it. With
/// `true` it takes the same steps as C. That takes longer the longer a list is,
/// and some tokens get the parse state of another place, as in C. All else that
/// a caller can see of the trees is the same.
///
/// # Safety
///
/// The parser is valid.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_set_exact_reuse(self_: *mut TSParser, exact: bool) {
    // SAFETY: see above.
    unsafe { &mut *self_ }.exact_reuse = exact;
}

/// `ts_parser_language`.
///
/// # Safety
///
/// The parser is valid.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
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
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_set_language(
    self_: *mut TSParser,
    language: *const TSLanguage,
) -> bool {
    // SAFETY: see above.
    let parser = unsafe { &mut *self_ };
    parser.reset();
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
    }
    parser.language = Some(tables);
    true
}

/// `ts_parser_logger`.
///
/// # Safety
///
/// The parser is valid.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_logger(self_: *const TSParser) -> TSLogger {
    // SAFETY: see above.
    unsafe { &*self_ }.lexer.logger
}

/// `ts_parser_set_logger`.
///
/// # Safety
///
/// The parser is valid, and the logger stays valid until another one is set.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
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
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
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
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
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
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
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
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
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
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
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
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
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
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_set_wasm_store(self_: *mut TSParser, store: *mut c_void) {
    // SAFETY: see above.
    unsafe { &mut *self_ }.wasm_store = store;
}

/// `ts_parser_take_wasm_store`.
///
/// # Safety
///
/// The parser is valid.
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
pub unsafe extern "C" fn ts_parser_take_wasm_store(self_: *mut TSParser) -> *mut c_void {
    // SAFETY: see above.
    std::mem::replace(&mut unsafe { &mut *self_ }.wasm_store, null_mut())
}

/// `TSStringInput`.
struct StringInput {
    text: *const c_char,
    length: u32,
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
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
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
#[cfg_attr(feature = "capi", unsafe(no_mangle))]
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
    let input = TSInput {
        payload: (&raw mut input).cast(),
        read: Some(read_string),
        encoding,
        decode: None,
    };
    // SAFETY: see above. The payload lives until the end of the call.
    unsafe { ts_parser_parse(self_, old_tree, input) }
}
