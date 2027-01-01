//! Low-level pure-Rust parser and concrete syntax tree types.
//!
//! For application code, start with the generated `grammar::parse` for
//! typed values or `grammar::parse_document` for a tree and diagnostics.
//! This module works directly with language tables.
//!
//! # Key types
//!
//! - [`crate::pure_parser::Parser`] is the main entry point. Call
//!   [`parse_string`](crate::pure_parser::Parser::parse_string) to parse
//!   source code.
//! - [`crate::pure_parser::ParseResult`] contains an optional
//!   [`crate::pure_parser::ParsedNode`] root and a list of
//!   [`crate::pure_parser::ParseError`] values. Check the errors even
//!   when a root exists. Recovery can produce a tree with errors.
//! - [`crate::pure_parser::ParsedNode`] is a concrete syntax tree node
//!   with child accessors, byte ranges, and node-kind queries.
#![cfg_attr(feature = "strict_docs", allow(missing_docs))]

// The deterministic LR engine. A cell with several actions follows one of
// them. The GLR engine is `adze_glr_core::Driver`.

pub(crate) mod dense;
pub(crate) mod extra;
mod helpers;
mod progress;
mod recovery;
mod reuse;
pub(crate) mod timeout;
mod types;
#[cfg(test)]
pub(crate) mod work_budget_tests;

use crate::external_scanner::generated::{LanguageScanner, ScannedToken, StateError};
use crate::lex::native_callback::{Adjacency, InvalidToken, LexContext, is_separator, lex_once};
use helpers::{advance_point, append_sentinel, subtree_to_node_with};
use progress::ProgressBudget;
#[cfg(feature = "glr")]
pub(crate) use recovery::unusable_token_end;
use recovery::{Recovery, Repair, error_node};
pub(crate) use reuse::NodeReuse;
use reuse::{Cursor, Goal};
use timeout::ParseTimeout;
pub(crate) use types::Subtree;
use types::{ExternalState, Lexer, StackEntry};
pub use types::{ParseError, ParseResult, ParsedNode, ParsedNodeBuilder};

use std::ffi::{CStr, c_char, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

// Import ABI types from tablegen
pub type TSSymbol = u16;
pub type TSStateId = u16;
#[allow(dead_code)]
pub type TSFieldId = u16;

impl TSLanguage {
    /// ACTION includes both the internal token range (including EOF)
    /// and the external terminal columns that follow it.
    fn terminal_columns(&self) -> u16 {
        self.token_count
            .saturating_add(self.external_token_count)
            .min(self.symbol_count)
            .min(u32::from(u16::MAX)) as u16
    }

    /// A native module can have both dense and pair-stream rows.
    /// Mixed tables must supply the storage for both readers.
    pub(crate) fn validate_table_storage(&self) -> Result<(), &'static str> {
        if self.large_state_count > self.state_count {
            return Err("Invalid language: large_state_count exceeds state_count");
        }
        if self.large_state_count > 0
            && (self.parse_table.is_null() || self.parse_actions.is_null())
        {
            return Err(
                "Invalid language: large_state_count > 0 but parse_table/parse_actions is null",
            );
        }
        if (self.large_state_count == 0 || self.large_state_count < self.state_count)
            && (self.small_parse_table.is_null() || self.small_parse_table_map.is_null())
        {
            return Err(
                "Invalid language: small table path missing small_parse_table/small_parse_table_map",
            );
        }
        Ok(())
    }

    /// Resolve a syntax rule to its shareable metadata slot.
    pub(crate) fn production_for_rule(&self, rule_index: usize) -> Option<u16> {
        if rule_index >= self.rule_count as usize {
            return None;
        }
        let production = if self.production_id_map.is_null() {
            u16::try_from(rule_index).ok()?
        } else {
            // SAFETY: the native ABI stores exactly rule_count map entries,
            // and rule_index is bounded above before pointer arithmetic.
            unsafe { *self.production_id_map.add(rule_index) }
        };
        ((production as u32) < self.production_id_count).then_some(production)
    }
}

/// Friendly name for [`TSSymbol`]; both names denote the same type.
pub type Symbol = TSSymbol;

/// Friendly name for [`TSStateId`]; both names denote the same type.
pub type StateId = TSStateId;

/// Friendly name for [`TSFieldId`]; both names denote the same type.
pub type FieldId = TSFieldId;

/// Lex state for external scanners
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct TSLexState {
    pub lex_state: u16,
    pub external_lex_state: u16,
}

/// Friendly name for [`TSLexState`]; both names denote the same type.
pub type LexState = TSLexState;

// Language version constants
pub const TREE_SITTER_LANGUAGE_VERSION: u32 = 15;
pub const TREE_SITTER_MIN_COMPATIBLE_LANGUAGE_VERSION: u32 = 13;

/// Wrapper for raw pointers to make them Sync
#[repr(transparent)]
pub struct SyncPtr(*const u8);

unsafe impl Sync for SyncPtr {}

impl SyncPtr {
    pub const fn new(ptr: *const u8) -> Self {
        Self(ptr)
    }

    pub const fn as_ptr(&self) -> *const u8 {
        self.0
    }
}

/// A position in a text document expressed as zero-based row and column.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Point {
    /// Zero-based line number.
    pub row: u32,
    /// Zero-based column offset (in bytes, not characters).
    pub column: u32,
}

/// Generated language description consumed by the pure-Rust LR parser.
///
/// A parser starts without a language. Call [`Parser::set_language`] with
/// the static tables from `grammar::language()` before parsing. See the
/// `language.rs` example in the crate README. For application code, prefer
/// the grammar's generated entry points, which handle engine selection.
///
/// ```
/// use adze::pure_parser::Parser;
///
/// let mut parser = Parser::new();
/// let result = parser.parse_string("1 + 2 * 3");
/// assert!(result.root.is_none());
/// assert!(!result.errors.is_empty());
/// ```
#[derive(Debug)]
// Define full TSLanguage for pure-Rust implementation - matches Tree-sitter ABI 15
#[repr(C)]
#[derive(Copy, Clone)]
pub struct TSLanguage {
    pub version: u32,
    pub symbol_count: u32,
    pub alias_count: u32,
    pub token_count: u32,
    pub external_token_count: u32,
    pub state_count: u32,
    pub large_state_count: u32,
    pub production_id_count: u32,
    pub field_count: u32,
    pub max_alias_sequence_length: u16,
    pub production_id_map: *const u16, // rule_count entries, RuleId -> ProductionId
    pub parse_table: *const u16,
    pub small_parse_table: *const u16,
    pub small_parse_table_map: *const u32,
    pub parse_actions: *const TSParseAction,
    pub symbol_names: *const *const u8,
    pub field_names: *const *const u8,
    pub field_map_slices: *const u16,
    pub field_map_entries: *const u16,
    pub symbol_metadata: *const u8,
    pub public_symbol_map: *const TSSymbol,
    pub alias_map: *const u16,
    pub alias_sequences: *const TSSymbol,
    pub lex_modes: *const TSLexState,
    pub lex_fn: Option<unsafe extern "C" fn(*mut c_void, TSLexState) -> bool>,
    pub keyword_lex_fn: Option<unsafe extern "C" fn(*mut c_void, TSStateId) -> TSSymbol>,
    pub keyword_capture_token: TSSymbol,
    pub external_scanner: ExternalScanner,
    pub primary_state_ids: *const TSStateId,
    pub production_lhs_index: *const u16, // LHS symbols in table index space
    pub production_count: u16,            // Number of productions
    pub eof_symbol: u16,                  // Column index of EOF (usually 0)
    pub rules: *const TSRule,             // Syntax metadata indexed by RuleId
    pub rule_count: u16,                  // Length of rules and production_id_map
}

/// Friendly name for [`TSLanguage`]; both names denote the same type.
pub type Language = TSLanguage;

/// Rule metadata for Tree-sitter grammars
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TSRule {
    pub lhs: u16,    // SymbolId of LHS
    pub rhs_len: u8, // number of symbols on RHS
    pub _pad: u8,    // TREE_SITTER_ORDER for an imported grammar, else 0
}

/// Value of [`TSRule::_pad`] in a parser generated from a Tree-sitter grammar.
const TREE_SITTER_ORDER: u8 = 1;
/// Bit of [`TSRule::_pad`] for a rule that adds an element to a repetition. The
/// rule before it reads the first element alone.
#[cfg(feature = "glr")]
const CONTINUES: u8 = 2;
/// Bit of [`TSRule::_pad`] for a hidden rule with one part and no names. Where
/// a state can do nothing else, Tree-sitter's tables leave the rule out.
#[cfg(feature = "glr")]
const UNIT: u8 = 4;
/// Bit of [`TSRule::_pad`] in an imported grammar whose primary states are
/// followed by the numbers of trees that count for each state.
#[cfg(feature = "glr")]
const COUNTED: u8 = 8;
/// Bit of [`TSRule::_pad`] in an imported grammar that leaves so many decisions
/// open that only Tree-sitter's own steps lead to its tree.
#[cfg(feature = "glr")]
const FOLLOWED: u8 = 16;

impl TSLanguage {
    /// Whether the parser was generated from a Tree-sitter grammar. Where Adze
    /// and Tree-sitter choose differently, such a parser follows Tree-sitter.
    pub(crate) fn is_imported(&self) -> bool {
        // SAFETY: `rules` has `rule_count` entries, so at least one.
        !self.rules.is_null()
            && self.rule_count > 0
            && unsafe { (*self.rules)._pad } & TREE_SITTER_ORDER != 0
    }

    /// The target of a shift that does not fit below the reduction tag. Such
    /// states are numbered behind the last rule.
    pub(crate) fn wide_shift(&self, action_index: usize) -> Option<TSStateId> {
        let rule_count = usize::from(self.rule_count);
        let beyond = action_index.checked_sub(0x8001 + rule_count)?;
        if rule_count == 0 || action_index >= 0xFFFD {
            return None;
        }
        u16::try_from(0x8000 + beyond)
            .ok()
            .filter(|state| u32::from(*state) < self.state_count)
    }

    /// Whether a rule adds an element to a repetition that has some already.
    #[cfg(feature = "glr")]
    pub(crate) fn continues(&self, rule: usize) -> bool {
        rule > 0 && self.has_rule_bit(rule, CONTINUES)
    }

    /// Whether a rule only gives its one part another hidden name.
    #[cfg(feature = "glr")]
    pub(crate) fn is_unit(&self, rule: usize) -> bool {
        self.has_rule_bit(rule, UNIT)
    }

    /// Whether `primary_state_ids` has a second number for each state.
    #[cfg(feature = "glr")]
    pub(crate) fn has_counted_trees(&self) -> bool {
        self.has_rule_bit(0, COUNTED)
    }

    /// Whether to parse with Tree-sitter's own steps.
    #[cfg(feature = "glr")]
    pub(crate) fn is_followed(&self) -> bool {
        self.has_rule_bit(0, FOLLOWED)
    }

    #[cfg(feature = "glr")]
    fn has_rule_bit(&self, rule: usize, bit: u8) -> bool {
        // SAFETY: a generated language has `rule_count` rules.
        !self.rules.is_null()
            && rule < usize::from(self.rule_count)
            && unsafe { (*self.rules.add(rule))._pad } & bit != 0
    }

    /// Where parsing starts. Tree-sitter's lexer steps over a byte order mark
    /// at the start of the text, and grammars written for it do not allow one.
    pub(crate) fn text_start(&self, source: &[u8]) -> usize {
        const BYTE_ORDER_MARK: &[u8] = "\u{FEFF}".as_bytes();
        if source.starts_with(BYTE_ORDER_MARK) && self.is_imported() {
            BYTE_ORDER_MARK.len()
        } else {
            0
        }
    }
}

/// Friendly name for [`TSRule`]; both names denote the same type.
pub type Rule = TSRule;

// SAFETY: TSLanguage is a read-only structure that doesn't contain any mutable state.
// All pointers point to static data that is never modified after initialization.
unsafe impl Sync for TSLanguage {}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct TSParseAction {
    pub action_type: u8,
    pub extra: u8,
    pub child_count: u8,
    pub dynamic_precedence: i8,
    pub symbol: TSSymbol,
}

/// Friendly name for [`TSParseAction`]; both names denote the same type.
pub type ParseAction = TSParseAction;

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct ExternalScanner {
    pub states: *const u8,
    /// Native symbol columns. A non-null map with a scan callback has
    /// `external_token_count + 1` entries, with index zero reserved.
    /// Without a callback the generator stores exactly `external_token_count`
    /// entries, starting at index zero. With a callback and a null map,
    /// result symbols 1 through `external_token_count` are native columns.
    pub symbol_map: *const TSSymbol,
    pub create: Option<unsafe extern "C" fn() -> *mut c_void>,
    pub destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    pub scan: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *const bool) -> bool>,
    pub serialize: Option<unsafe extern "C" fn(*mut c_void, *mut u8) -> u32>,
    pub deserialize: Option<unsafe extern "C" fn(*mut c_void, *const u8, u32)>,
}

impl ExternalScanner {
    pub const fn default() -> Self {
        Self {
            states: std::ptr::null(),
            symbol_map: std::ptr::null(),
            create: None,
            destroy: None,
            scan: None,
            serialize: None,
            deserialize: None,
        }
    }
}

impl Default for ExternalScanner {
    fn default() -> Self {
        Self::default()
    }
}

pub struct Parser {
    language: Option<&'static TSLanguage>,
    stack: Vec<StackEntry>,
    timeout_micros: u64,
    cancellation_flag: Option<Arc<AtomicBool>>,
    lexer: Option<Lexer>,
    // An invalid successful callback terminates this parse. The final
    // raw error carries its byte position, even after prior recovery.
    invalid_lexer_result: Option<InvalidToken>,
}

/// What one pass over the parse loop produced.
struct Run {
    root: Option<Subtree>,
    /// Skipped nodes before and after the root's own children.
    before_root: Vec<Subtree>,
    after_root: Vec<Subtree>,
    errors: Vec<ParseError>,
    /// The entry that met the goal of a partial parse.
    piece: Option<StackEntry>,
    /// False after a reduction the table could not complete.
    trusted: bool,
    /// Where in the text the run stopped.
    reached: usize,
}

impl Run {
    /// White space that the root leaves out. Tree-sitter's lexer steps over
    /// it, so its root starts behind.
    fn leading_blanks(&self, language: &TSLanguage) -> &[Subtree] {
        if !language.is_imported() {
            return &[];
        }
        let blank = |node: &&Subtree| node.is_extra && is_separator(language, node.symbol);
        let blanks = self.before_root.iter().take_while(blank).count();
        self.before_root.get(..blanks).unwrap_or_default()
    }

    fn into_result(
        self,
        language: &'static TSLanguage,
        kept: &mut [Option<ParsedNode>],
    ) -> ParseResult {
        let blanks = self.leading_blanks(language).len();
        let (mut before, after) = (self.before_root, self.after_root);
        before.drain(..blanks);
        let language = Some(language as *const _);
        let root = self.root.map(|root| {
            let mut root = subtree_to_node_with(root, language, kept);
            if before.is_empty() && after.is_empty() {
                return root;
            }
            // Prefix attachments precede semantic children; the selected
            // entry's deferred suffix follows them. Keep encounter order
            // even at zero-width occurrences.
            let mut convert = |node| subtree_to_node_with(node, language, kept);
            let mut children: Vec<_> = before.into_iter().map(&mut convert).collect();
            children.append(&mut root.children);
            children.extend(after.into_iter().map(convert));
            root.children = children;
            root.include_child_bounds();
            // The root is no longer the node that its production built.
            let nodes = root
                .children
                .iter()
                .filter_map(|child| child.reuse.as_deref());
            let nodes = nodes.fold(1u32, |sum, reuse| sum.saturating_add(reuse.nodes));
            if let Some(reuse) = root.reuse.as_deref_mut() {
                reuse.rebuild_always(nodes);
            }
            root
        });
        ParseResult {
            root,
            errors: self.errors,
        }
    }
}

/// How to run the parse loop.
#[derive(Default)]
struct Plan<'run, 'tree> {
    /// Stop where the rest of an earlier parse would repeat, or fail.
    goal: Option<&'run Goal>,
    /// Earlier nodes the parser may take.
    cursor: Option<&'run mut Cursor<'tree>>,
    /// Record what a later parse needs to keep these nodes.
    record: bool,
}

impl Parser {
    /// Creates a new parser with no language assigned.
    ///
    /// Call [`set_language`](Self::set_language) before parsing.
    pub fn new() -> Self {
        Parser {
            language: None,
            stack: Vec::new(),
            timeout_micros: 0,
            cancellation_flag: None,
            lexer: None,
            invalid_lexer_result: None,
        }
    }

    /// Sets the language (grammar) that this parser will use.
    ///
    /// # Errors
    ///
    /// Returns `Err` with a description if the language's ABI version is
    /// incompatible or if required table pointers are null.
    pub fn set_language(&mut self, language: &'static TSLanguage) -> Result<(), String> {
        // Validate language version
        if language.version < TREE_SITTER_MIN_COMPATIBLE_LANGUAGE_VERSION
            || language.version > TREE_SITTER_LANGUAGE_VERSION
        {
            return Err(format!(
                "Incompatible language version: {}",
                language.version
            ));
        }

        language.validate_table_storage()?;

        // Symbol metadata & names must be present
        if language.symbol_names.is_null() || language.symbol_metadata.is_null() {
            return Err("Invalid language: missing symbol_names or symbol_metadata".to_string());
        }

        // Field names can be null if field_count == 0
        if language.field_count > 0 && language.field_names.is_null() {
            return Err("Invalid language: field_count > 0 but field_names is null".to_string());
        }

        self.language = Some(language);
        self.reset();
        Ok(())
    }

    /// Returns the currently assigned language, if any.
    pub fn language(&self) -> Option<&'static TSLanguage> {
        self.language
    }

    /// Sets the maximum time (in microseconds) the parser may run.
    ///
    /// A value of `0` (the default) disables the clock. On bare WebAssembly
    /// (`wasm32-unknown-unknown`), a nonzero timeout stops the parse at its
    /// first timeout check because the standard library has no clock there.
    pub fn set_timeout_micros(&mut self, timeout: u64) {
        self.timeout_micros = timeout;
    }

    /// Sets a shared flag that cancels a parse once it becomes `true`.
    ///
    /// Keep a clone of the [`Arc`] to cancel from another thread. The parser
    /// holds the flag until it is replaced or cleared with `None`, so later
    /// parses observe it too.
    pub fn set_cancellation_flag(&mut self, flag: Option<Arc<AtomicBool>>) {
        self.cancellation_flag = flag;
    }

    /// Resets the parser state, discarding any partial parse progress.
    pub fn reset(&mut self) {
        self.invalid_lexer_result = None;
        self.discard_stack_iteratively();
    }

    #[cfg(feature = "pure-rust")]
    pub(crate) fn invalid_lexer_result(&self) -> Option<InvalidToken> {
        self.invalid_lexer_result
    }

    /// Release owned partial trees without recursing through a reduction chain.
    fn discard_stack_iteratively(&mut self) {
        drop_iteratively(std::mem::take(&mut self.stack));
    }

    /// Parses a UTF-8 string and returns a [`ParseResult`].
    ///
    /// This is the primary entry point for parsing. A language must be set via
    /// [`set_language`](Self::set_language) before calling this method.
    pub fn parse_string(&mut self, source: &str) -> ParseResult {
        self.parse_bytes_plain(source.as_bytes(), LexContext::GeneratedDriver)
    }

    /// Parses a UTF-8 string, reusing unchanged nodes from a previous tree.
    ///
    /// The result equals [`parse_string`](Self::parse_string) on the same
    /// source. See [`pure_incremental`](crate::pure_incremental) for when a
    /// tree can be reused.
    pub fn parse_string_with_tree(
        &mut self,
        source: &str,
        old_tree: Option<&crate::pure_incremental::Tree>,
    ) -> ParseResult {
        let old = old_tree.map(|tree| (tree.root.clone(), tree.source()));
        self.parse_reusing(source.as_bytes(), LexContext::GeneratedDriver, old)
            .0
    }

    /// Parses raw bytes of source code and returns a [`ParseResult`].
    pub fn parse_bytes(&mut self, source: &[u8]) -> ParseResult {
        self.parse_bytes_plain(source, LexContext::RawBytes)
    }

    /// Parses raw bytes, reusing unchanged nodes from a previous tree.
    pub fn parse_bytes_with_tree(
        &mut self,
        source: &[u8],
        old_tree: Option<&crate::pure_incremental::Tree>,
    ) -> ParseResult {
        let old = old_tree.map(|tree| (tree.root.clone(), tree.source()));
        self.parse_reusing(source, LexContext::RawBytes, old).0
    }

    /// Parse everything and record nothing for a later parse.
    fn parse_bytes_plain(&mut self, source: &[u8], context: LexContext) -> ParseResult {
        self.parse_bytes_observing(source, context, |_| {}, |_, _, _, _, _, _| {})
    }

    /// Observe reductions in this invocation's native table, before hidden
    /// unary elision removes the selected rule. IDs/columns are local to the
    /// assigned language. RHS children exclude pending extras; field_id is the
    /// physical value *after* this production's field map was applied, not a
    /// claim that every carried field originated in this production.
    ///
    /// This is an internal producer, not a complete-document capability. A parse
    /// may recover or fail after committed reductions. Legacy tables without
    /// explicit syntax rules and malformed reductions with missing RHS children
    /// provide no such observations. The normal path has
    /// a statically empty observer and allocates no event or trace collection.
    pub(crate) fn parse_bytes_observing(
        &mut self,
        source: &[u8],
        context: LexContext,
        // Every recoverable error owns a token. Report its end in
        // error order without changing the public raw ParseError.
        recovered: impl FnMut(usize),
        observe: impl FnMut(
            adze_ir::RuleId,
            adze_ir::ProductionId,
            TSSymbol,
            std::ops::Range<usize>,
            &[Subtree],
            bool,
        ),
    ) -> ParseResult {
        let Some(language) = self.language else {
            return ParseResult {
                root: None,
                errors: vec![ParseError {
                    work_limit: None,
                    position: 0,
                    point: Point { row: 0, column: 0 },
                    expected: vec![],
                    found: 0,
                }],
            };
        };
        let timeout = ParseTimeout::start(self.timeout_micros);
        self.start(source, context);
        let plan = Plan::default();
        self.run_observing(language, source, plan, &timeout, recovered, observe)
            .into_result(language, &mut [])
    }

    /// Load the input and return to the initial state.
    fn start(&mut self, source: &[u8], context: LexContext) {
        #[cfg(all(feature = "runtime-e2e", feature = "pure-rust"))]
        crate::__private::engine_observation::record(
            crate::__private::engine_observation::Event::LrInput,
        );
        self.reset();
        let scanned = self
            .language
            .filter(|language| language.external_scanner.scan.is_some());
        // Initialize lexer with sentinel byte to prevent OOB reads. `source`
        // is arbitrary bytes, so a real trailing 0x00 must not be mistaken
        // for the sentinel (see `append_sentinel`).
        self.lexer = Some(Lexer {
            input: append_sentinel(source),
            context,
            adjacency: self.language().map(Adjacency::new).unwrap_or_default(),
            position: 0,
            external: scanned.map(|language| {
                let scanner = LanguageScanner::new(language);
                let initial = scanner.save();
                ExternalState {
                    oversized: matches!(initial, Err(StateError::TooLarge(_))),
                    committed: initial.ok(),
                    scanner,
                    pending: None,
                    declined: None,
                    later: Vec::new(),
                }
            }),
        });
    }

    fn cancelled(&self) -> bool {
        self.cancellation_flag
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
            || crate::parse_stop::requested()
    }

    /// Run the parse loop, recording what a later parse needs.
    fn run(
        &mut self,
        language: &'static TSLanguage,
        source: &[u8],
        goal: Option<&Goal>,
        cursor: Option<&mut Cursor<'_>>,
        timeout: &ParseTimeout,
    ) -> Run {
        let plan = Plan {
            goal,
            cursor,
            record: true,
        };
        self.run_observing(
            language,
            source,
            plan,
            timeout,
            |_| {},
            |_, _, _, _, _, _| {},
        )
    }

    /// The parse loop. A partial parse supplies its own stack base and goal.
    fn run_observing(
        &mut self,
        language: &'static TSLanguage,
        source: &[u8],
        plan: Plan<'_, '_>,
        timeout: &ParseTimeout,
        mut recovered: impl FnMut(usize),
        mut observe: impl FnMut(
            adze_ir::RuleId,
            adze_ir::ProductionId,
            TSSymbol,
            std::ops::Range<usize>,
            &[Subtree],
            bool,
        ),
    ) -> Run {
        let Plan {
            goal,
            mut cursor,
            record,
        } = plan;
        // The initial state is always state 0 in a properly generated parser
        if goal.is_none() {
            self.discard_stack_iteratively();
            let position = language.text_start(source);
            let column = position as u32;
            let start = Point { row: 0, column };
            self.stack.push(StackEntry::base(0, position, start));
            if let Some(lexer) = &mut self.lexer {
                lexer.adjacency.restart(position, false);
            }
        }
        self.invalid_lexer_result = None;
        let mut trusted = true;
        let mut piece = None;
        let (mut position, mut point) = self
            .stack
            .last()
            .map_or((0, Point::default()), |base| (base.position, base.point));
        let mut errors = Vec::new();
        // The last repair left out a token, and nothing was read since.
        let mut in_skipped_run = false;
        // Prefix non-RHS attachments retain their actual encounter order.
        let mut prefix_nodes: Vec<Subtree> = Vec::new();

        // Main parsing loop
        let mut progress = ProgressBudget::new(self.stack.len());
        let mut recovery = Recovery::default();
        // A token of the scanner that has only led to a reduction so far.
        let mut kept: Option<Token> = None;
        loop {
            if let Err(work_limit) =
                progress.admit_iteration(position.min(source.len()), self.stack.len())
            {
                // A work refusal is a checkpoint, not an unexpected source token.
                // Recompute its point from the bounded byte position; lexing may
                // have inspected ahead without advancing the parser frontier.
                let position = position.min(source.len());
                let point = advance_point(Point { row: 0, column: 0 }, &source[..position]);
                errors.push(ParseError {
                    work_limit: Some(work_limit),
                    position,
                    point,
                    expected: vec![],
                    found: 0,
                });
                break;
            }

            // Check timeout
            if timeout.expired() {
                errors.push(ParseError {
                    work_limit: None,
                    position,
                    point,
                    expected: vec![],
                    found: 0,
                });
                break;
            }

            // Check cancellation
            if self.cancelled() {
                errors.push(ParseError {
                    work_limit: None,
                    position,
                    point,
                    expected: vec![],
                    found: 0,
                });
                break;
            }

            // Get current state
            let current_state = match self.stack.last() {
                Some(entry) => entry.state,
                None => break,
            };

            if let Some(goal) = goal {
                if self.stack.len() == 2 && current_state == goal.state && position == goal.position
                {
                    // Both parses now stand in the same state before the same
                    // text, so everything that follows is already known.
                    piece = self.stack.pop();
                    break;
                }
                if position > goal.position {
                    break;
                }
            }

            let separated = |lexer: &Lexer| lexer.adjacency.separated(position);
            let separated = self.lexer.as_ref().is_some_and(separated);
            if let Some(found) = cursor
                .as_deref_mut()
                .and_then(|cursor| cursor.find(current_state, separated, position))
            {
                // It was read in front of this node.
                kept = None;
                if let Some(extra) = found.pending.last()
                    && let Some(lexer) = &mut self.lexer
                {
                    let range = extra.start_byte..extra.end_byte;
                    let separator = is_separator(language, extra.symbol);
                    lexer.adjacency.skip(source, range, separator);
                }
                in_skipped_run = false;
                position = found.position;
                point = found.point;
                self.stack.push(StackEntry {
                    state: found.state,
                    subtree: Some(found.node),
                    position,
                    point,
                    pending: found.pending,
                    settled: found.settled,
                    dirty: false,
                });
                continue;
            }

            // Lex next token
            // As in Tree-sitter, the text is not read again after a
            // reduction, unless the token has no use in the new state.
            let kept_token = kept.take().filter(|token| {
                !matches!(
                    self.get_action(language, current_state, token.symbol),
                    Action::Error
                )
            });
            let mut token =
                kept_token.unwrap_or_else(|| self.lex_token(language, current_state, position));
            if self.invalid_lexer_result.is_some() {
                errors.push(ParseError {
                    work_limit: None,
                    position,
                    point,
                    expected: Vec::new(),
                    found: token.symbol,
                });
                break;
            }

            // A rule can also require a scanner token that is an extra
            // elsewhere. Only an extra leaves the parser in its state. The
            // lexer can give such a token too.
            if token.is_extra
                && u32::from(token.symbol) >= language.token_count
                && self.extra_start(language, token.symbol).is_none()
                && match self.get_action(language, current_state, token.symbol) {
                    Action::Shift(next) => next != current_state,
                    Action::Reduce(_) => true,
                    _ => false,
                }
            {
                token.is_extra = false;
            }

            let extra_start = self
                .extra_start(language, token.symbol)
                .filter(|_| token.is_extra);
            let compound = extra_start.and_then(|inside| {
                let at = (position, point);
                self.parse_extra(language, source, inside, &token, at, timeout)
            });
            if let Some(extra) = &compound {
                token.length = extra.position - position;
                token.padding = extra.tree.start_byte.saturating_sub(position);
                token.settled = extra.settled;
                // The scanner's state is committed already.
                token.is_external = false;
            } else if extra_start.is_some() {
                token.is_extra = false;
                token.is_invalid = true;
            }

            // An external scanner may skip padding before its token.
            // A reused node can end past the source, which the checks below refuse.
            let token_start = position.saturating_add(token.padding);
            let token_point = source
                .get(position..token_start)
                .map_or(point, |padding| advance_point(point, padding));

            // Handle extra tokens (like whitespace)
            if token.is_extra {
                // Safety check: ensure token length doesn't exceed remaining input
                if position + token.length > source.len() {
                    errors.push(ParseError {
                        work_limit: None,
                        position,
                        point,
                        expected: vec![], // Empty since this is a bounds error, not a parsing error
                        found: token.symbol,
                    });
                    break;
                }

                // Create a subtree for the extra token
                let token_end = position + token.length;
                self.skip_extra(language, token.symbol, position..token_end);
                let end_point = advance_point(point, &source[position..token_end]);
                if self.commit_external_state(&token) || compound.is_some() {
                    recovery.settled = recovery.settled.max(token_end);
                }
                let extra = compound.map(|extra| extra.tree).unwrap_or(Subtree {
                    symbol: token.symbol,
                    children: Vec::new(),
                    start_byte: token_start,
                    end_byte: token_end,
                    start_point: token_point,
                    end_point,
                    is_extra: true,
                    is_error: false,
                    is_missing: false,
                    display_alias: None,
                    field_id: None,
                    promoted_from: None,
                    reuse: record.then(|| {
                        let mut reuse = NodeReuse::new(current_state, current_state);
                        reuse.ahead = NodeReuse::ahead_of(token_end, token.settled);
                        Box::new(reuse)
                    }),
                });

                // Extras are not grammar RHS children. Keep them beside the
                // semantic entry until a retained nonterminal can own them.
                if let Some(top) = self.stack.last_mut() {
                    top.settled = top.settled.max(token.settled);
                    if top.subtree.is_some() {
                        top.pending.push(extra);
                    } else if goal.is_some() {
                        // This belongs to a node outside the piece.
                        break;
                    } else {
                        prefix_nodes.push(extra);
                    }
                    top.position = token_end;
                    top.point = end_point;
                } else {
                    prefix_nodes.push(extra);
                }

                // Advance position and point
                position = token_end;
                point = end_point;
                continue;
            }

            // Track parsing progress

            // Get action for current state and token
            // Lexical failure and an EOF column returned before physical EOF
            // must never reduce/accept an otherwise valid source prefix (#1174).
            let action = if token.is_invalid
                || (token.symbol == language.eof_symbol && position < source.len())
            {
                Action::Error
            } else {
                self.get_action(language, current_state, token.symbol)
            };
            // Debug logging for arithmetic parsing
            if source.len() < 20 {
                //if current_state == 0 && position == 0 {
                self.dump_row(language, 0);
                //}
                let _byte_repr = if position < source.len() {
                    format!(
                        "'{}' (0x{:02x})",
                        source[position] as char, source[position]
                    )
                } else {
                    "EOF".to_string()
                };
                // eprintln!(
                // "DEBUG: Position={}, State={}, token symbol={}, action={:?}, current_byte={}, stack_len={}",
                // position,
                // current_state,
                // token.symbol,
                // action,
                // _byte_repr,
                // self.stack.len()
                // );
                // eprintln!(
                // "DEBUG: Stack size: {}, token.length={}",
                // self.stack.len(),
                // token.length
                // );
            }
            match action {
                Action::Shift(next_state) => {
                    // Safety check: ensure token length doesn't exceed remaining input
                    if position + token.length > source.len() {
                        errors.push(ParseError {
                            work_limit: None,
                            position,
                            point,
                            expected: vec![], // Empty since this is a bounds error, not a parsing error
                            found: token.symbol,
                        });
                        break;
                    }

                    // Create leaf node
                    let token_end = position + token.length;
                    let end_point = advance_point(point, &source[position..token_end]);
                    if self.commit_external_state(&token) {
                        recovery.settled = recovery.settled.max(token_end);
                    }
                    let subtree = Subtree {
                        symbol: token.symbol,
                        children: Vec::new(),
                        start_byte: token_start,
                        end_byte: token_end,
                        start_point: token_point,
                        end_point,
                        is_extra: token.is_extra,
                        is_error: false,
                        is_missing: false,
                        display_alias: None,
                        field_id: None,
                        promoted_from: None,
                        reuse: record.then(|| {
                            let mut reuse = NodeReuse::new(current_state, next_state);
                            reuse.separated = separated;
                            reuse.ahead = NodeReuse::ahead_of(token_end, token.settled);
                            Box::new(reuse)
                        }),
                    };

                    // Push onto stack
                    self.stack.push(StackEntry {
                        state: next_state,
                        subtree: Some(subtree),
                        position: token_end,
                        point: end_point,
                        pending: Vec::new(),
                        settled: token.settled,
                        dirty: false,
                    });

                    // Advance position (using safe calculation)
                    in_skipped_run = false;
                    position = token_end;
                    point = end_point;

                    if position < 10 {
                        ////eprintln!($
                        //    "DEBUG: Advanced position to {} (after {} bytes), continuing to next token",
                        //    position, token.length
                        //);
                    }
                    // Don't break here! We need to continue the loop
                    // break;
                }

                Action::Reduce(rule_id) => {
                    kept = language.is_imported().then_some(token);
                    let settled = record.then_some(token.settled);
                    let floor = usize::from(goal.is_some());
                    if !self.reduce(language, rule_id, source, floor, settled, &mut observe) {
                        if goal.is_some() {
                            break;
                        }
                        // The table is broken. Neither take nor offer nodes.
                        cursor = None;
                        trusted = false;
                        // Reduction failed - record error and try to recover
                        errors.push(ParseError {
                            work_limit: None,
                            position,
                            point,
                            expected: self.get_expected_symbols(language, current_state),
                            found: token.symbol,
                        });

                        // Simple recovery: skip token and continue
                        kept = None;
                        position += token.length;
                        recovered(position);
                        point = advance_point(point, &source[position - token.length..position]);
                    }
                    // Important: Don't advance position after reduce!
                    // The same token needs to be processed again with the new state
                    continue;
                }

                Action::Accept => {
                    ////eprintln!("DEBUG: Got ACCEPT action!");
                    // Parse successful
                    if goal.is_none()
                        && let Some(entry) = self.stack.pop()
                        && let Some(root) = entry.subtree
                    {
                        self.discard_stack_iteratively();
                        return Run {
                            root: Some(root),
                            before_root: prefix_nodes,
                            after_root: entry.pending,
                            errors,
                            piece: None,
                            trusted,
                            reached: position,
                        };
                    }
                    break;
                }

                Action::Error => {
                    if goal.is_some() {
                        break;
                    }
                    let mistake = position;
                    let token = self.whole_unusable_token(language, &mut recovery, position, token);
                    let mut expected = self.get_expected_symbols(language, current_state);
                    if !recovery.exhausted() {
                        self.keep_usable(language, &mut expected);
                    }
                    let end_byte = position.saturating_add(token.length).min(source.len());
                    let end_point = advance_point(point, &source[position..end_byte]);
                    let repair = self.choose_repair(
                        language,
                        &mut recovery,
                        &expected,
                        position,
                        end_byte,
                        point,
                    );
                    if let Some(top) = self.stack.last_mut() {
                        top.dirty = true;
                    }

                    // One error for each repair. The offending text is the
                    // token here, except that a needless final separator is
                    // itself the mistake.
                    let mut error = ParseError {
                        work_limit: None,
                        position,
                        point,
                        expected: Vec::new(),
                        found: token.symbol,
                    };
                    let mut error_end = end_byte;
                    if repair == Repair::DropSeparator
                        && let Some(separator) =
                            self.stack.last().and_then(|entry| entry.subtree.as_ref())
                    {
                        error.position = separator.start_byte;
                        error.point = separator.start_point;
                        error.found = separator.symbol;
                        error_end = separator.end_byte;
                        expected = vec![language.eof_symbol];
                    }
                    error.expected = expected;
                    // Nothing was read since the last token was left out, so
                    // this belongs to the same mistake. Input without any
                    // usable text still reports its end.
                    let repeated = in_skipped_run && (self.stack.len() > 1 || end_byte > position);
                    if !repeated {
                        errors.push(error);
                        recovered(error_end);
                    }
                    in_skipped_run = repair == Repair::Skip;

                    if let Repair::InsertAt(_, (at, at_point)) = repair {
                        // The parser reads this white space again.
                        if let Some(top) = self.stack.last_mut() {
                            top.pending.retain(|node| node.start_byte < at);
                        }
                        self.set_adjacency(Adjacency::new(language));
                        (position, point) = (at, at_point);
                    }
                    if let Repair::Earlier { keep, at, .. } = repair {
                        let given_up = self.stack.split_off(keep);
                        drop_iteratively(given_up);
                        if let Some(top) = self.stack.last_mut() {
                            top.pending.retain(|node| node.start_byte < at.0);
                        }
                        if keep == 1 {
                            prefix_nodes.retain(|node| node.start_byte < at.0);
                        }
                        self.go_back(language, at.0);
                        (position, point) = at;
                    }
                    // Text that no repair keeps, and the symbols it lacked.
                    let (keep, resume, missing) = match repair {
                        Repair::Skip => (self.stack.len(), end_byte, Vec::new()),
                        Repair::Insert(symbol)
                        | Repair::InsertAt(symbol, _)
                        | Repair::Earlier { symbol, .. } => {
                            (self.stack.len(), position, vec![symbol])
                        }
                        Repair::Replace(symbol) => (self.stack.len(), end_byte, vec![symbol]),
                        Repair::Complete(symbols) => (self.stack.len(), position, symbols),
                        Repair::Discard {
                            keep,
                            resume,
                            adjacency,
                        } => {
                            self.set_adjacency(adjacency);
                            (keep, resume, Vec::new())
                        }
                        Repair::DropSeparator => (self.stack.len() - 1, position, Vec::new()),
                        Repair::Stop => {
                            // Keep the fact that input was missing here.
                            break;
                        }
                    };
                    let resume_point = advance_point(point, &source[position..resume]);
                    let nodes =
                        if keep == self.stack.len() && resume == end_byte && end_byte > position {
                            vec![error_node(
                                token.symbol,
                                position..end_byte,
                                point..end_point,
                            )]
                        } else {
                            self.discard(language, keep, position..resume, point..resume_point)
                        };
                    let Some(top) = self.stack.last_mut() else {
                        break;
                    };
                    top.dirty = true;
                    top.settled = usize::MAX;
                    if top.subtree.is_some() {
                        top.pending.extend(nodes);
                    } else {
                        prefix_nodes.extend(nodes);
                    }
                    top.position = resume;
                    top.point = resume_point;
                    position = resume;
                    point = resume_point;
                    recovery.settled = mistake.max(position) + 1;
                    let inserted = missing.into_iter().all(|symbol| {
                        self.insert_missing(
                            language,
                            symbol,
                            source,
                            (position, point),
                            record,
                            &mut observe,
                        )
                    });
                    if !inserted {
                        break;
                    }
                }
            }
        }

        self.discard_stack_iteratively();
        Run {
            root: None,
            before_root: Vec::new(),
            after_root: Vec::new(),
            errors,
            piece,
            trusted,
            reached: position,
        }
    }

    /// Keep the scanner's state once its token is on the stack. A reduction
    /// scans the same token again, which must start from the earlier state.
    /// Returns whether it is another state than before.
    fn commit_external_state(&mut self, token: &Token) -> bool {
        if token.is_external
            && let Some(external) = self
                .lexer
                .as_mut()
                .and_then(|lexer| lexer.external.as_mut())
            && let Some(state) = external.pending.take()
        {
            let changed = external.committed.as_ref() != Some(&state);
            external.committed = Some(state);
            return changed;
        }
        false
    }

    /// Lex a token at the current position
    fn lex_token(&mut self, language: &TSLanguage, state: TSStateId, position: usize) -> Token {
        let token = self.lex_first(language, state, position);
        // Tree-sitter takes an empty token before white space, and before the
        // end of the input. The scanner tokens behind it come next.
        let behind = token.symbol == language.eof_symbol || is_separator(language, token.symbol);
        if token.is_external || token.is_invalid || !behind {
            return token;
        }
        self.scan_behind(language, state, position).unwrap_or(token)
    }

    /// A scanner token that the state takes behind an empty token.
    fn scan_behind(
        &mut self,
        language: &TSLanguage,
        state: TSStateId,
        position: usize,
    ) -> Option<Token> {
        self.find_later(language, state);
        self.scan_external(language, position, |external, source| {
            external.scan_later(source, position, state)
        })
    }

    /// The token of a `scan`. One that cannot stand ends the parse.
    fn scan_external(
        &mut self,
        language: &TSLanguage,
        position: usize,
        scan: impl FnOnce(&mut ExternalState, &[u8]) -> Result<Option<ScannedToken>, InvalidToken>,
    ) -> Option<Token> {
        let lexer = self.lexer.as_mut()?;
        // The parser's sentinel is not part of the scanner's source.
        let source = lexer.input.split_last()?.1;
        let external = lexer.external.as_mut()?;
        let token = match scan(external, source) {
            Ok(token) => token?,
            Err(error) => {
                self.invalid_lexer_result = Some(error);
                return Some(Token {
                    is_invalid: true,
                    ..Token::internal(language.eof_symbol, 0, false)
                });
            }
        };
        let symbol = external.scanner.column(token.slot);
        let splits_character = !matches!(lexer.context, LexContext::RawBytes)
            && [token.start, token.end]
                .iter()
                .any(|&at| matches!(source.get(at), Some(0x80..=0xbf)));
        let is_invalid = token.start < position || token.end > source.len() || splits_character;
        if is_invalid {
            self.invalid_lexer_result = Some(InvalidToken::Range);
        }
        Some(Token {
            symbol,
            length: token.end.saturating_sub(position),
            padding: token.start.saturating_sub(position),
            is_extra: !is_invalid && self.is_extra_symbol(language, symbol),
            is_invalid,
            is_external: true,
            settled: usize::MAX,
        })
    }

    /// Work out [`ExternalState::later`] for `state`.
    fn find_later(&mut self, language: &TSLanguage, state: TSStateId) {
        let external = self
            .lexer
            .as_ref()
            .and_then(|lexer| lexer.external.as_ref());
        let Some(external) = external.filter(|_| language.is_imported()) else {
            return;
        };
        let known = external.later.get(usize::from(state));
        if known.is_some_and(Option::is_some) || language.lex_modes.is_null() {
            return;
        }
        // SAFETY: `lex_modes` holds one entry for each of `state_count` states.
        let mode = (u32::from(state) < language.state_count)
            .then(|| unsafe { *language.lex_modes.add(usize::from(state)) });
        let first = mode.map(|mode| (external.scanner).valid_slots(state, mode.external_lex_state));
        let used = |slot| {
            let action = self.get_action(language, state, external.scanner.column(slot));
            !matches!(action, Action::Error)
        };
        let slots = 0..language.external_token_count as usize;
        let mut later: Vec<bool> = slots.map(used).collect();
        let more = |first: Vec<bool>| later.iter().zip(first).any(|(used, first)| *used && !first);
        if !first.is_some_and(more) {
            later.clear();
        }
        let external = self
            .lexer
            .as_mut()
            .and_then(|lexer| lexer.external.as_mut());
        if let Some(external) = external {
            let known = &mut external.later;
            if known.len() <= usize::from(state) {
                known.resize(usize::from(state) + 1, None);
            }
            if let Some(known) = known.get_mut(usize::from(state)) {
                *known = Some(later);
            }
        }
    }

    /// A token of the scanner for the state, or else one of the lexer.
    fn lex_first(&mut self, language: &TSLanguage, state: TSStateId, position: usize) -> Token {
        // Get lex state for current parser state with null pointer check
        // SAFETY: `language.lex_modes` is a raw pointer to an array of TSLexState.
        // The null check and bounds check (state < state_count) guard the dereference.
        let lex_mode = unsafe {
            if !language.lex_modes.is_null() && state < language.state_count as u16 {
                *language.lex_modes.add(state as usize)
            } else {
                TSLexState {
                    lex_state: 0,
                    external_lex_state: 0,
                }
            }
        };

        // The scanner goes first, and the lexer covers what it declines. It
        // also runs at the end of the input, where it can close open blocks.
        if lex_mode.external_lex_state != 0 {
            let first = |external: &mut ExternalState, source: &[u8]| {
                if external.declined == Some(position) {
                    return Ok(None);
                }
                let valid = (external.scanner).valid_slots(state, lex_mode.external_lex_state);
                external.scan(source, position, &valid)
            };
            if let Some(token) = self.scan_external(language, position, first) {
                return token;
            }
        }
        let lexer = match self.lexer.as_mut() {
            Some(l) => l,
            None => {
                debug_assert!(
                    language.eof_symbol < language.token_count as u16,
                    "EOF symbol {} must be within token range [0, {})",
                    language.eof_symbol,
                    language.token_count
                );
                return Token::internal(language.eof_symbol, 0, false);
            }
        };

        // Check for EOF (accounting for sentinel byte)
        if position >= lexer.input.len() - 1 {
            debug_assert!(
                language.eof_symbol < language.token_count as u16,
                "EOF symbol {} must be within token range [0, {})",
                language.eof_symbol,
                language.token_count
            );
            return Token {
                settled: lexer.input.len(),
                ..Token::internal(language.eof_symbol, 0, false)
            }; // EOF
        }

        if let Some(lex_fn) = language.lex_fn {
            // The parser's sentinel is outside the callback's source. A
            // real trailing NUL remains available to the generated lexer.
            let source = &lexer.input[..lexer.input.len() - 1];
            let Some((symbol, end)) = lex_once(
                lex_fn,
                source,
                position,
                lexer.adjacency.mode(lex_mode, position),
            ) else {
                let invalid = Token::invalid(language.eof_symbol, &source[position..]);
                if let Some(token) = self.scan_behind(language, state, position) {
                    return token;
                }
                let found = self.lexer.as_mut().and_then(|lexer| {
                    let source = lexer.input.split_last()?.1;
                    let external = lexer.external.as_mut().filter(|_| language.is_imported());
                    external?.scan_any(source, position)
                });
                let Some(found) = found else {
                    return invalid;
                };
                return match self.get_action(language, state, found.symbol) {
                    Action::Error => invalid,
                    _ => Token {
                        is_extra: self.is_extra_symbol(language, found.symbol),
                        ..found
                    },
                };
            };
            if let Err(error) = lexer.context.check(language, source, position, symbol, end) {
                self.invalid_lexer_result = Some(error);
                return Token {
                    is_invalid: true,
                    ..Token::internal(symbol, 0, false)
                };
            }
            return Token {
                settled: crate::lex::lookahead::settled(end, source.len()),
                ..Token::internal(
                    symbol,
                    end - position,
                    self.is_extra_symbol(language, symbol),
                )
            };
        }
        // Fallback: simple character-by-character lexing
        // Safe access with bounds check (accounting for sentinel)
        if position >= lexer.input.len() - 1 {
            // At EOF - return EOF symbol from language
            debug_assert!(
                language.eof_symbol < language.token_count as u16,
                "EOF symbol {} must be within token range [0, {})",
                language.eof_symbol,
                language.token_count
            );
            return Token {
                settled: lexer.input.len(),
                ..Token::internal(language.eof_symbol, 0, false)
            };
        }

        let ch = lexer.input[position];
        //eprintln!("DEBUG lex_token: Fallback lexing at position={}, ch={:?} ({})", position, ch as char, ch);

        // Skip whitespace as extras
        if ch.is_ascii_whitespace() {
            let mut len = 1;
            while position + len < lexer.input.len() - 1  // Account for sentinel
                && lexer.input[position + len].is_ascii_whitespace()
            {
                len += 1;
            }
            return Token {
                settled: position + len + 1,
                ..Token::internal(1, len, true)
            };
        }

        // Single character tokens
        Token {
            settled: position + 1,
            ..Token::internal(ch as u16, 1, false)
        }
    }

    /// Check if a symbol is marked as hidden (starts with _)
    fn is_hidden_symbol(&self, language: &TSLanguage, symbol: TSSymbol) -> bool {
        // SAFETY: `symbol_metadata` points to a static array of `symbol_count`
        // entries. `symbol` is bounds-checked before dereferencing.
        unsafe {
            if symbol < language.symbol_count as u16 {
                let metadata_ptr = language.symbol_metadata;
                if metadata_ptr.is_null() {
                    return false;
                }

                let metadata = *metadata_ptr.add(symbol as usize);
                // Check if HIDDEN flag is set (0x04)
                let is_hidden = (metadata & 0x04) != 0;
                // Also check if NOT VISIBLE (0x01 is visible flag)
                let not_visible = (metadata & 0x01) == 0;
                is_hidden || not_visible
            } else {
                false
            }
        }
    }

    /// Tell the lexer about an extra that it steps over.
    fn skip_extra(
        &mut self,
        language: &TSLanguage,
        symbol: TSSymbol,
        range: std::ops::Range<usize>,
    ) {
        let Some(lexer) = &mut self.lexer else {
            return;
        };
        let separator = is_separator(language, symbol);
        if let Some(external) = &mut lexer.external {
            external.declined = separator.then_some(range.end);
        }
        lexer.adjacency.skip(&lexer.input, range, separator);
    }

    /// Check if a symbol is marked as extra (e.g., whitespace)
    fn is_extra_symbol(&self, language: &TSLanguage, symbol: TSSymbol) -> bool {
        // SAFETY: Same invariants as `is_hidden_symbol` — static metadata array
        // with bounds check on `symbol`.
        unsafe {
            if symbol < language.symbol_count as u16 {
                let metadata_ptr = language.symbol_metadata;
                if metadata_ptr.is_null() {
                    //eprintln!("ERROR: metadata_ptr is NULL!");
                    return false;
                }

                // Debug: print first few metadata bytes
                if symbol == 3 || symbol == 4 {
                    ////eprintln!("DEBUG metadata array dump for symbol {}:", symbol);
                    for i in 0..std::cmp::min(9, language.symbol_count) {
                        let _byte = *metadata_ptr.add(i as usize);
                        //eprintln!("  metadata[{}] = {:#x}", i, byte);
                    }
                }

                let metadata = *metadata_ptr.add(symbol as usize);
                // Check if HIDDEN flag is set (0x04)

                ////eprintln!($
                //"DEBUG is_extra_symbol: symbol={}, metadata_ptr={:p}, offset={}, metadata={:#x}, is_hidden={}",
                //symbol, metadata_ptr, symbol as usize, metadata, is_hidden
                //);
                (metadata & 0x04) != 0
            } else {
                false
            }
        }
    }

    /// Debug helper: dump a parse table row
    #[allow(dead_code)]
    fn dump_row(&self, language: &TSLanguage, state: u16) {
        // SAFETY: Reads from static parse table arrays. All accesses are bounded
        // by `large_state_count`, `symbol_count`, and `state_count`.
        unsafe {
            let large_state_count = language.large_state_count as usize;
            let token_count = language.terminal_columns();

            // eprintln!("=== Dumping state {} ===", state);
            // eprintln!(
            // "token_count: {}, symbol_count: {}",
            // language.token_count, language.symbol_count
            // );

            if (state as usize) >= large_state_count {
                let map_index = (state as usize) - large_state_count;
                let start_offset = (*language.small_parse_table_map.add(map_index)) as usize;
                let end_offset = (*language.small_parse_table_map.add(map_index + 1)) as usize;

                // eprintln!(
                // "Small state: map_index={}, start={}, end={}",
                // map_index, start_offset, end_offset
                // );

                let mut offset = start_offset;
                while offset + 1 < end_offset {
                    let s = *language.small_parse_table.add(offset);
                    let _v = *language.small_parse_table.add(offset + 1);
                    offset += 2;

                    let _kind = if s < token_count { "TOK " } else { "GOTO" };
                    // eprintln!("  {:>4} {:>5} -> action {}", kind, s, v);
                }
            } else {
                // eprintln!("Large state - dense row in parse_table");
            }
        }
    }

    /// Get goto state for a non-terminal after reduction
    /// Note: symbol parameter is a table column index, not a symbol ID
    fn get_goto(
        &self,
        language: &TSLanguage,
        state: TSStateId,
        symbol: TSSymbol, // Actually a column index in table space
    ) -> Option<TSStateId> {
        // eprintln!(
        // "DEBUG get_goto: state={}, col_idx={}, token_count={}, symbol_count={}",
        // state, symbol, language.token_count, language.symbol_count
        // );
        // SAFETY: All pointer reads into `parse_table`, `small_parse_table`, and
        // `small_parse_table_map` are guarded by bounds checks against
        // `state_count`, `symbol_count`, and `large_state_count`.
        unsafe {
            // Check bounds
            if state >= language.state_count as u16 || symbol >= language.symbol_count as u16 {
                // eprintln!(
                // "  Bounds check failed: state >= {} or symbol >= {}",
                // language.state_count, language.symbol_count
                // );
                return None;
            }

            let large_state_count = language.large_state_count as usize;
            let symbol_count = language.symbol_count as usize;
            let token_count = language.terminal_columns();

            // Only non-terminals have goto entries
            if symbol < token_count {
                // eprintln!(
                // "  Symbol {} is a token (< {}), no goto",
                // symbol, token_count
                // );
                return None;
            }
            // eprintln!(
            // "  Column {} is a non-terminal (>= {}), checking goto",
            // symbol, token_count
            // );
            // eprintln!(
            // "  large_state_count={}, state={}, is_large={}",
            // large_state_count,
            // state,
            // (state as usize) < large_state_count
            // );

            if (state as usize) < large_state_count {
                // LARGE STATE: Dense row in parse_table
                let base = (state as usize) * symbol_count;
                let index = base + (symbol as usize);
                let goto_state = *language.parse_table.add(index);

                // eprintln!(
                // "  Large state: base={}, index={}, goto_state={}",
                // base, index, goto_state
                // );

                if goto_state != 0 {
                    return Some(goto_state);
                }
            } else {
                // SMALL STATE: Look for goto entry
                let map_index = (state as usize) - large_state_count;
                let start_offset = (*language.small_parse_table_map.add(map_index)) as usize;
                let end_offset = (*language.small_parse_table_map.add(map_index + 1)) as usize;

                // eprintln!(
                // "  Small state: map_index={}, start_offset={}, end_offset={}",
                // map_index, start_offset, end_offset
                // );

                let mut offset = start_offset;
                while offset + 1 < end_offset {
                    let entry_col = *language.small_parse_table.add(offset) as usize;
                    let entry_val = *language.small_parse_table.add(offset + 1);
                    // eprintln!(
                    // "    Entry at offset {}: col={}, val={}",
                    // offset, entry_col, entry_val
                    // );
                    offset += 2;

                    // Check if this is the column we're looking for
                    if entry_col == symbol as usize {
                        // This entry is for a non-terminal (symbol >= token_count was checked above)
                        // The value is the goto state

                        // Debug guard: verify this is a nonterminal column
                        debug_assert!(
                            symbol >= token_count,
                            "get_goto should only find NT columns: {} >= {}",
                            symbol,
                            token_count
                        );

                        // eprintln!(
                        // "    Found match for column {}! goto_state={}",
                        // symbol, entry_val
                        // );
                        if entry_val != 0 {
                            return Some(entry_val);
                        }
                        return None;
                    }
                }
                // eprintln!("    No match found for column {}", symbol);
            }
            None
        }
    }

    /// Get parse action for state and symbol
    fn get_action(&self, language: &TSLanguage, state: TSStateId, symbol: TSSymbol) -> Action {
        // Debug dump state 0 once
        use std::sync::Once;
        static DUMP_ONCE: Once = Once::new();
        if state == 0 {
            DUMP_ONCE.call_once(|| self.dump_row(language, 0));
        }

        // Look up action in parse table
        // SAFETY: All pointer reads into `parse_table`, `small_parse_table`, and
        // `small_parse_table_map` are guarded by bounds checks on `state` and
        // `symbol` against `state_count` and `symbol_count`.
        unsafe {
            // Check bounds
            if state >= language.state_count as u16 || symbol >= language.symbol_count as u16 {
                return Action::Error;
            }

            let large_state_count = language.large_state_count as usize;
            let symbol_count = language.symbol_count as usize;
            let token_count = language.terminal_columns();

            // Only tokens (not non-terminals) are valid lookaheads
            if symbol >= token_count {
                return Action::Error;
            }

            // Sanity checks
            debug_assert!((language.token_count as usize) <= language.symbol_count as usize);
            debug_assert!((state as usize) < language.state_count as usize);

            if (state as usize) < large_state_count {
                // LARGE STATE: Dense row in parse_table
                // Layout: parse_table[(state * symbol_count) + lookahead]
                let base = (state as usize) * symbol_count;
                let index = base + (symbol as usize);

                // Large states use the main parse_table
                let action_value = *language.parse_table.add(index);

                if action_value != 0 {
                    if let Some(action) = language.native_dense_action(action_value) {
                        use adze_glr_core::Action as Indexed;
                        return match action {
                            Indexed::Shift(target) => Action::Shift(target.0),
                            // The LR reduction boundary takes one-based
                            // syntax indices for both representations.
                            Indexed::Reduce(rule) => {
                                rule.0.checked_add(1).map_or(Action::Error, Action::Reduce)
                            }
                            Indexed::Accept => Action::Accept,
                            _ => Action::Error,
                        };
                    }
                    return self.decode_action(language, action_value as usize);
                }
            } else {
                // SMALL STATE: Compressed row in small_parse_table
                // Format is direct (symbol, action) pairs
                let map_index = (state as usize) - large_state_count;

                // Read u32 offsets properly!
                let start_offset = (*language.small_parse_table_map.add(map_index)) as usize;
                let end_offset = (*language.small_parse_table_map.add(map_index + 1)) as usize;

                // Parse direct (column, value) pairs
                let mut offset = start_offset;

                while offset + 1 < end_offset {
                    let entry_col = *language.small_parse_table.add(offset);
                    let entry_val = *language.small_parse_table.add(offset + 1);
                    offset += 2;

                    // Check if this is the column we're looking for
                    // For tokens, symbol ID equals column index (by design)
                    if entry_col == symbol {
                        // Verify this is a token column (should always be true when called from get_action)
                        debug_assert!(
                            entry_col < token_count,
                            "get_action should only look at token columns"
                        );
                        if entry_val != 0 {
                            return self.decode_action(language, entry_val as usize);
                        }
                        return Action::Error;
                    }
                }
            }
        }

        Action::Error
    }

    /// Decode action from parse table
    fn decode_action(&self, language: &TSLanguage, action_index: usize) -> Action {
        // Decode action from index
        //
        // Action Encoding Contract (must match tablegen/src/compress.rs):
        // ┌──────────┬──────────────┬──────────────────┐
        // │ Encoding │ Meaning      │ Bits             │
        // ├──────────┼──────────────┼──────────────────┤
        // │ 0x0000   │ Error        │ 0000000000000000 │
        // │ 0x0001   │ Shift(1)     │ 0nnnnnnnnnnnnnnn │
        // │ 0x7FFF   │ Shift(32767) │ 0111111111111111 │
        // │ 0x8000   │ Invalid      │ 1000000000000000 │
        // │ 0x8001   │ Reduce(1)    │ 1000000000000001 │
        // │ 0x8001+n │ Shift(32768) │ after n rules    │
        // │ 0xFFFC   │ the last one │ 1111111111111100 │
        // │ 0xFFFD   │ Recover      │ 1111111111111101 │
        // │ 0xFFFE   │ Error        │ 1111111111111110 │
        // │ 0xFFFF   │ Accept       │ 1111111111111111 │
        // └──────────┴──────────────┴──────────────────┘
        //
        // IMPORTANT: Order matters!
        // 1. Check Accept (0xFFFF) FIRST - it has high bit set and would match Reduce
        // 2. Check Error (0x0000) SECOND - it would otherwise match Shift(0)
        // 3. Check Reduce (high bit set)
        // 4. Everything else is Shift

        if action_index == 0xFFFF {
            // Accept action (encoded as 0xFFFF in compression)
            Action::Accept
        } else if matches!(action_index, 0 | 0x8000 | 0xFFFD | 0xFFFE) {
            // As in dense rows, recovery enters the LR error path.
            // No reserved value can select a syntax reduction.
            Action::Error
        } else if let Some(next_state) = language.wide_shift(action_index) {
            Action::Shift(next_state)
        } else if action_index & 0x8000 != 0 {
            // Reduce action (high bit set)
            let production_id = (action_index & 0x7FFF) as u16;
            Action::Reduce(production_id)
        } else {
            // Shift action (low values, no high bit)
            let next_state = action_index as u16;
            Action::Shift(next_state)
        }
    }

    /// Get the LHS symbol index for a production from the production_lhs_index array
    #[inline]
    fn lhs_index_of(&self, language: &TSLanguage, production_index: u16) -> u16 {
        // SAFETY: Caller ensures `production_index < production_id_count`.
        // `production_lhs_index` is a static array of at least that many entries.
        unsafe { *language.production_lhs_index.add(production_index as usize) }
    }

    /// The left side and child count of the rule a REDUCE action names.
    fn rule_shape(&self, language: &TSLanguage, production_id: u16) -> Option<(TSSymbol, usize)> {
        // Rule numbers in the table start at one.
        let rule_index = production_id.checked_sub(1)?;
        let production_index = language.production_for_rule(usize::from(rule_index))?;
        // Syntax shape is RuleId-keyed; metadata sharing does not imply
        // equal child counts or LHS symbols.
        if !language.rules.is_null() {
            // SAFETY: `production_for_rule` checked the index against
            // `rule_count`, the length of `rules`.
            let rule = unsafe { &*language.rules.add(usize::from(rule_index)) };
            return Some((rule.lhs, usize::from(rule.rhs_len)));
        }
        if language.parse_actions.is_null() || language.production_lhs_index.is_null() {
            return None;
        }
        // SAFETY: `production_index` is below `production_id_count`, and both
        // static arrays hold an entry for every production.
        let action = unsafe { &*language.parse_actions.add(usize::from(production_index)) };
        Some((
            self.lhs_index_of(language, production_index),
            usize::from(action.child_count),
        ))
    }

    /// Perform a reduction
    fn reduce(
        &mut self,
        language: &TSLanguage,
        production_id: u16,
        source: &[u8],
        // Entries at the bottom that belong to an unfinished outer parse.
        floor: usize,
        // Where the lookahead was settled, when nodes are recorded.
        settled: Option<usize>,
        observe: &mut impl FnMut(
            adze_ir::RuleId,
            adze_ir::ProductionId,
            TSSymbol,
            std::ops::Range<usize>,
            &[Subtree],
            bool,
        ),
    ) -> bool {
        if source.len() < 20 {
            // eprintln!(
            // "DEBUG reduce: Reducing with production_id={} (from parse table)",
            // production_id
            // );
            // eprintln!(
            // "DEBUG reduce: Stack before reduction has {} entries",
            // self.stack.len()
            // );
            for entry in self.stack.iter() {
                if let Some(ref _subtree) = entry.subtree {
                    // eprintln!(
                    // "  Stack[{}]: state={}, symbol={}",
                    // i, entry.state, subtree.symbol
                    // );
                } else {
                    // eprintln!("  Stack[{}]: state={}, no subtree", i, entry.state);
                }
            }
        }

        // Tree-sitter uses 1-based production IDs in the parse table
        // We need to subtract 1 and then use production_id_map
        if production_id == 0 {
            ////eprintln!("DEBUG reduce: Invalid production_id=0 (production IDs are 1-based)");
            return false;
        }

        let zero_based_id = production_id - 1;

        let Some(production_index) = language.production_for_rule(zero_based_id as usize) else {
            return false;
        };
        let Some((symbol, child_count)) = self.rule_shape(language, production_id) else {
            return false;
        };

        if source.len() < 20 {
            // eprintln!(
            // "DEBUG reduce: Production {} (index {}) reduces to symbol {} with {} children (token_count={})",
            // production_id, production_index, symbol, child_count, language.token_count
            // );
            debug_assert!(
                symbol >= language.token_count as u16,
                "LHS symbol {} should be a non-terminal (>= token_count {})",
                symbol,
                language.token_count
            );
        }

        // If child_count is 3 but we only have 2 items on stack, something is wrong
        if child_count > self.stack.len() {
            ////eprintln!($
            //    "DEBUG reduce: ERROR! Need {} children but stack only has {} items",
            //    child_count,
            //    self.stack.len()
            //);
            return false;
        }

        // Check if we have enough stack entries
        if self.stack.len() < child_count {
            return false;
        }

        // Validate the destination before consuming entries, so a bad
        // reduction cannot discard semantic nodes or pending attachments.
        let base = self.stack.len() - child_count;
        if base < floor {
            return false;
        }
        let prev_state = base
            .checked_sub(1)
            .and_then(|index| self.stack.get(index))
            .map_or(0, |entry| entry.state);
        let Some(goto_state) = self.get_goto(language, prev_state, symbol) else {
            return false;
        };
        let consumed_position = self.stack.last().map_or(0, |entry| entry.position);
        let consumed_point = self
            .stack
            .last()
            .map_or(Point { row: 0, column: 0 }, |entry| entry.point);
        let entries = self.stack.split_off(base);
        let mut decided = settled.unwrap_or(0);
        let mut dirty = false;
        let mut nodes = 1u32;
        let mut children = Vec::with_capacity(child_count);
        let mut attachments = Vec::with_capacity(child_count);
        for entry in entries {
            decided = decided.max(entry.settled);
            dirty |= entry.dirty;
            if let Some(node) = &entry.subtree {
                nodes += node.reuse.as_ref().map_or(1, |reuse| reuse.nodes);
            }
            if let Some(subtree) = entry.subtree {
                children.push(subtree);
                attachments.push(entry.pending);
            }
        }
        // Alias positions, like fields, address semantic children before
        // extras and recovery nodes are attached. Never infer a rule
        // from the surviving child's name, shape or byte range.
        #[cfg(feature = "pure-rust")]
        let aliases = if language.alias_count != 0 && children.len() == child_count {
            crate::decoder::alias_row(
                language,
                usize::from(production_index),
                language.production_id_count as usize,
            )
        } else {
            None
        }
        .unwrap_or_default();
        #[cfg(feature = "pure-rust")]
        for (child, &column) in children.iter_mut().zip(aliases) {
            // The alias names the hidden rule, not the child that replaced it.
            if column != 0 && u32::from(column) < language.symbol_count {
                nodes += u32::from(child.restore_hidden());
            }
        }
        // Field-map child indices describe semantic RHS slots, never
        // extras or recovery attachments.
        nodes += self.assign_field_ids_for_production(language, production_index, &mut children);
        #[cfg(feature = "pure-rust")]
        for (child, &column) in children.iter_mut().zip(aliases) {
            if let Some(alias) = std::num::NonZeroU16::new(column)
                && u32::from(column) < language.symbol_count
            {
                child.display_alias = Some(alias);
            }
        }
        let start_byte = children
            .first()
            .map_or(consumed_position, |node| node.start_byte);
        let end_byte = children
            .last()
            .map_or(consumed_position, |node| node.end_byte);
        let start_point = children
            .first()
            .map_or(consumed_point, |node| node.start_point);
        let end_point = children
            .last()
            .map_or(consumed_point, |node| node.end_point);
        let mut pending = Vec::new();

        // Check if this symbol is hidden (e.g., _Expression)
        let is_hidden = self.is_hidden_symbol(language, symbol);

        // Create parent node or unwrap if hidden
        let elide_unary = is_hidden && children.len() == 1;
        if !language.rules.is_null() && children.len() == child_count {
            // The goto and RHS pop have succeeded. Capture the executed
            // rule, not the child that may survive the elision below.
            observe(
                adze_ir::RuleId(zero_based_id),
                adze_ir::ProductionId(production_index),
                symbol,
                start_byte..end_byte,
                &children,
                elide_unary,
            );
        }
        let mut parent = if elide_unary {
            // Return the child directly, skipping the hidden wrapper
            if let Some(mut node) = children.pop() {
                node.promoted_from = Some(symbol);
                node
            } else {
                Subtree {
                    symbol,
                    children,
                    start_byte,
                    end_byte,
                    start_point,
                    end_point,
                    is_extra: false,
                    is_error: false,
                    is_missing: false,
                    display_alias: None,
                    field_id: None,
                    promoted_from: None,
                    reuse: None,
                }
            }
        } else {
            // Create the parent node normally
            Subtree {
                symbol,
                children,
                start_byte,
                end_byte,
                start_point,
                end_point,
                is_extra: false,
                is_error: false,
                is_missing: false,
                display_alias: None,
                field_id: None,
                promoted_from: None,
                reuse: None,
            }
        };

        // Attachments recorded after the last semantic child start at or
        // beyond that child's end, so they lie outside this production's
        // own span. They belong to the enclosing node in encounter order,
        // exactly as an extra between the last value and a closing
        // delimiter is a sibling of that value in tree-sitter. Keeping
        // them here would stretch `end_byte`/`end_point` over bytes this
        // node does not own, corrupting capture text and range math
        // (#1463). Attachments inside the production stay as children.
        if attachments.last().is_some_and(|after| !after.is_empty()) {
            pending = attachments.pop().unwrap_or_default();
        }
        // Attachments still listed here become children. Each is a leaf.
        let attached: usize = attachments.iter().map(Vec::len).sum();
        nodes += attached as u32;
        // A hidden unary rule promoted a retained container: the outer
        // attachment list trails that container, so it keeps propagating
        // instead of extending the promoted node. Only a node built by
        // this production owns its own ordered child slots.
        if !elide_unary && !parent.children.is_empty() {
            if attached > 0 {
                let semantic = std::mem::take(&mut parent.children);
                parent.children.reserve_exact(semantic.len() + attached);
                for (slot, child) in semantic.into_iter().enumerate() {
                    parent.children.push(child);
                    if let Some(after) = attachments.get_mut(slot) {
                        parent.children.append(after);
                    }
                }
            }
            Self::include_child_bounds(&mut parent);
        }
        if settled.is_some() {
            // An empty child does not show what came before the text.
            let first = if elide_unary {
                parent.reuse.as_deref()
            } else {
                let mut children = parent.children.iter();
                children
                    .find(|child| child.end_byte > child.start_byte)
                    .and_then(|child| child.reuse.as_deref())
            };
            let separated = first.is_some_and(|reuse| reuse.separated);
            if elide_unary {
                // The promoted node replaces its wrapper.
                nodes = parent.reuse.as_ref().map_or(0, |reuse| reuse.nodes);
            }
            // A promoted node may stand for one from an earlier tree.
            let kept = parent.reuse.as_ref().map_or(0, |reuse| reuse.kept);
            let gap = consumed_position.checked_sub(parent.end_byte);
            let gap = gap.and_then(|gap| u32::try_from(gap).ok());
            parent.reuse = match gap {
                Some(gap) if !dirty => {
                    let mut reuse = NodeReuse::new(prev_state, goto_state);
                    reuse.field_id = parent.field_id;
                    reuse.display_alias = parent.display_alias;
                    reuse.promoted_from = parent.promoted_from;
                    reuse.ahead = NodeReuse::ahead_of(parent.end_byte, decided);
                    reuse.gap = gap;
                    reuse.separated = separated;
                    reuse.nodes = nodes;
                    reuse.kept = kept;
                    Some(Box::new(reuse))
                }
                _ if kept != 0 => Some(Box::new(NodeReuse::unusable(kept))),
                _ => None,
            };
        }
        self.stack.push(StackEntry {
            state: goto_state,
            subtree: Some(parent),
            position: consumed_position,
            point: consumed_point,
            pending,
            settled: decided,
            dirty,
        });
        true
    }

    /// Extend a retained container around its actual ordered attachments.
    /// This never changes any child's lexical range or semantic field.
    fn include_child_bounds(node: &mut Subtree) {
        for child in &node.children {
            if child.start_byte < node.start_byte {
                node.start_byte = child.start_byte;
                node.start_point = child.start_point;
            }
            if child.end_byte > node.end_byte {
                node.end_byte = child.end_byte;
                node.end_point = child.end_point;
            }
        }
    }

    /// Give the children the fields of their slots. Returns how many hidden
    /// nodes that restored.
    fn assign_field_ids_for_production(
        &self,
        language: &TSLanguage,
        production_index: u16,
        children: &mut [Subtree],
    ) -> u32 {
        if children.is_empty()
            || language.field_count == 0
            || language.field_map_slices.is_null()
            || language.field_map_entries.is_null()
        {
            return 0;
        }

        let slices_len = language.production_id_count as usize * 2;
        // SAFETY: `field_map_slices` is non-null and points to static language data.
        let field_map_slices =
            unsafe { std::slice::from_raw_parts(language.field_map_slices, slices_len) };
        let slice_offset = production_index as usize * 2;
        if slice_offset + 1 >= field_map_slices.len() {
            return 0;
        }

        let slice_start = field_map_slices[slice_offset] as usize;
        let slice_length = field_map_slices[slice_offset + 1] as usize;
        if slice_length == 0 {
            return 0;
        }

        let entries_len = (slice_start + slice_length) * 2;
        // SAFETY: `field_map_entries` is non-null and points to static language data.
        let field_map_entries =
            unsafe { std::slice::from_raw_parts(language.field_map_entries, entries_len) };

        let mut restored = 0;
        for idx in 0..slice_length {
            let entry_offset = (slice_start + idx) * 2;
            if entry_offset + 1 >= field_map_entries.len() {
                break;
            }

            let packed_entry = ((field_map_entries[entry_offset + 1] as u32) << 16)
                | (field_map_entries[entry_offset] as u32);
            let field_id = (packed_entry & 0xFFFF) as u16;
            let child_index = ((packed_entry >> 16) & 0xFF) as usize;

            if child_index < children.len() && field_id < language.field_count as u16 {
                let child = &mut children[child_index];
                // The field belongs to the hidden rule. Its only child may
                // have a field of its own, which has to stay.
                if child.field_id.is_some_and(|own| own != field_id) {
                    restored += u32::from(child.restore_hidden());
                }
                child.field_id = Some(field_id);
                // This slot may have a second field, which is not the child's.
                child.promoted_from = None;
            }
        }
        restored
    }

    /// Look up the goto state for a non-terminal using the parse table.
    /// Returns `0` when no transition exists, mirroring Tree-sitter's ABI.
    #[allow(dead_code)]
    fn get_goto_state(
        &self,
        language: &TSLanguage,
        state: TSStateId,
        symbol: TSSymbol,
    ) -> TSStateId {
        self.get_goto(language, state, symbol).unwrap_or(0)
    }

    /// Expected input excludes automatically skipped extras, regardless of
    /// how the table encodes a shift back to the initial state.
    fn get_expected_symbols(&self, language: &TSLanguage, state: TSStateId) -> Vec<TSSymbol> {
        (0..language.terminal_columns())
            .filter(|&symbol| {
                !self.is_extra_symbol(language, symbol)
                    && !matches!(self.get_action(language, state, symbol), Action::Error)
            })
            .collect()
    }

    /// Parses the source again after an edit, reusing unchanged nodes.
    ///
    /// The edit is found by comparing the two texts, so `_edit` is not needed.
    pub fn reparse(
        &mut self,
        source: &str,
        old_tree: &crate::pure_incremental::Tree,
        _edit: &crate::pure_incremental::Edit,
    ) -> ParseResult {
        self.parse_string_with_tree(source, Some(old_tree))
    }
}

/// Token returned by lexer
#[derive(Debug, Clone, Copy)]
struct Token {
    symbol: TSSymbol,
    /// Bytes from the lexing position to the end of the token.
    length: usize,
    /// Bytes an external scanner skipped before the token.
    padding: usize,
    is_extra: bool,
    is_invalid: bool,
    is_external: bool,
    /// One past the last byte that decided this token. The input's end counts
    /// as a byte. `usize::MAX` when the lexer did not say.
    settled: usize,
}

impl Token {
    fn internal(symbol: TSSymbol, length: usize, is_extra: bool) -> Self {
        Self {
            symbol,
            length,
            padding: 0,
            is_extra,
            is_invalid: false,
            is_external: false,
            settled: usize::MAX,
        }
    }

    fn invalid(eof_symbol: TSSymbol, source: &[u8]) -> Self {
        let length = crate::lex::native_callback::recovery_width(source);
        Self {
            is_invalid: true,
            // The public diagnostic adapter already resolves a non-EOF source
            // position to its actual character. The invalid flag prevents this
            // diagnostic symbol from entering grammar ACTION lookup.
            ..Self::internal(eof_symbol, length, false)
        }
    }
}

/// Parse action
#[derive(Debug, Clone, Copy)]
enum Action {
    Shift(TSStateId),
    Reduce(u16),
    Accept,
    Error,
}
impl ParsedNode {
    /// Creates a builder for a synthetic parsed node.
    pub fn builder(
        symbol: TSSymbol,
        children: Vec<ParsedNode>,
        start_byte: usize,
        end_byte: usize,
    ) -> ParsedNodeBuilder {
        ParsedNodeBuilder::new(symbol, children, start_byte, end_byte)
    }

    /// Returns this node's symbol identifier in the grammar.
    pub fn symbol(&self) -> TSSymbol {
        self.symbol
    }

    /// Returns the inclusive start byte offset in the source.
    pub fn start_byte(&self) -> usize {
        self.start_byte
    }

    /// Returns the exclusive end byte offset in the source.
    pub fn end_byte(&self) -> usize {
        self.end_byte
    }

    /// Returns the start position as a row/column [`Point`].
    pub fn start_point(&self) -> Point {
        self.start_point
    }

    /// Returns the end position as a row/column [`Point`].
    pub fn end_point(&self) -> Point {
        self.end_point
    }

    /// Returns the number of direct children of this node.
    pub fn child_count(&self) -> usize {
        self.children.len()
    }

    /// Returns the child at the given index, or `None` if out of bounds.
    pub fn child(&self, index: usize) -> Option<&ParsedNode> {
        self.children.get(index)
    }

    /// Returns a slice of all direct children.
    pub fn children(&self) -> &[ParsedNode] {
        &self.children
    }

    /// Returns `true` if this node is an "extra" token (e.g., whitespace).
    pub fn is_extra(&self) -> bool {
        self.is_extra
    }

    /// Returns `true` if this node represents a parse error.
    pub fn is_error(&self) -> bool {
        self.is_error
    }

    /// Returns `true` if this node was inserted by error recovery to represent
    /// a missing token.
    pub fn is_missing(&self) -> bool {
        self.is_missing
    }

    /// Returns `true` if this node or any descendant is an error or missing node.
    pub fn has_error(&self) -> bool {
        let mut pending = vec![self];
        while let Some(node) = pending.pop() {
            if node.is_error || node.is_missing {
                return true;
            }
            pending.extend(node.children.iter().rev());
        }
        false
    }

    /// Returns `true` if this is a named (non-anonymous) grammar symbol.
    pub fn is_named(&self) -> bool {
        self.is_named
    }

    /// Returns the UTF-8 text that this node spans in the given source.
    ///
    /// # Errors
    ///
    /// Returns [`Utf8Error`](std::str::Utf8Error) if the byte range is not
    /// valid UTF-8, or if the byte range is out of bounds.
    #[allow(invalid_from_utf8)]
    pub fn utf8_text<'a>(&self, source: &'a [u8]) -> Result<&'a str, std::str::Utf8Error> {
        let text = source.get(self.start_byte..self.end_byte).ok_or_else(|| {
            // Create a valid Utf8Error by attempting to parse invalid UTF-8
            let invalid = [0x80, 0x80]; // Invalid UTF-8 sequence
            std::str::from_utf8(&invalid).unwrap_err()
        })?;
        std::str::from_utf8(text)
    }

    /// Creates a [`ChildWalker`] for cursor-style traversal of this node's
    /// children.
    pub fn walk(&self) -> ChildWalker<'_> {
        ChildWalker {
            children: &self.children,
            index: 0,
        }
    }

    /// Returns the grammar rule name (kind) of this node.
    ///
    /// When a [`TSLanguage`] is available the name is looked up from the
    /// language's symbol table; otherwise a hardcoded fallback is used.
    pub fn kind(&self) -> &str {
        if let Some(language) = self.language {
            // SAFETY: `language` is a valid pointer to a TSLanguage that outlives
            // this node. `symbol_names` is a static array of `symbol_count` C
            // strings. `self.symbol` is bounds-checked before indexing.
            unsafe {
                let language = &*language;
                if self.symbol < language.symbol_count as u16 {
                    let symbol_names = std::slice::from_raw_parts(
                        language.symbol_names,
                        language.symbol_count as usize,
                    );
                    let name_ptr = symbol_names[self.symbol as usize];
                    let c_str = CStr::from_ptr(name_ptr as *const c_char);
                    c_str.to_str().unwrap_or("unknown")
                } else {
                    "unknown"
                }
            }
        } else {
            // Fallback for when language is not available
            match self.symbol {
                0 => "end",
                1 => "*",
                2 => "_2",
                3 => "_6",
                4 => "-",
                5 => "Expression",
                6 => "Whitespace__whitespace",
                7 => "Whitespace",
                8 => "Expression_Sub_1",
                9 => "Expression_Sub",
                10 => "rule_10",
                _ => "unknown",
            }
        }
    }

    /// Look through hidden nodes that hold exactly one value.
    ///
    /// LR reduction never builds such a node: it returns the child itself.
    /// The streaming GLR tree keeps it, so a positional constructor slot
    /// uses this to see the same value for either parser.
    #[cfg(feature = "pure-rust")]
    pub(crate) fn through_hidden_unary(&self) -> &Self {
        let mut node = self;
        while node.is_hidden() && !node.is_error && !node.is_missing {
            let mut values = node.children.iter().filter(|child| !child.is_extra);
            match (values.next(), values.next()) {
                (Some(value), None) => node = value,
                _ => break,
            }
        }
        node
    }

    #[cfg(feature = "pure-rust")]
    fn is_hidden(&self) -> bool {
        let Some(language) = self.language else {
            return false;
        };
        // SAFETY: `language` outlives this node, as in `kind`. Metadata has
        // one entry for each symbol and `symbol` is bounds-checked first.
        let metadata = unsafe {
            let language = &*language;
            if language.symbol_metadata.is_null() || u32::from(self.symbol) >= language.symbol_count
            {
                return false;
            }
            *language.symbol_metadata.add(usize::from(self.symbol))
        };
        // The same visibility bits as the parser's `is_hidden_symbol`.
        metadata & 0x04 != 0 || metadata & 0x01 == 0
    }

    /// Returns the field name for this node within its parent, when the
    /// assigned language can resolve [`field_id`](Self::field_id).
    ///
    /// Field ids index the language's `field_names` table directly (the
    /// parser only assigns ids below `field_count`). Returns `None` when
    /// the node carries no field id, has no language, or the language's
    /// field-name table cannot resolve the id.
    pub fn field_name(&self) -> Option<&str> {
        let field_id = self.field_id?;
        let language = self.language?;
        // SAFETY: `language` is a valid pointer to a TSLanguage that outlives
        // this node. `field_names` is a static array of `field_count` C-string
        // pointers. `field_id` is bounds-checked before indexing and the
        // resulting pointer is null-checked before calling `CStr::from_ptr`.
        unsafe {
            let language = &*language;
            if language.field_names.is_null() || u32::from(field_id) >= language.field_count {
                return None;
            }
            let field_names =
                std::slice::from_raw_parts(language.field_names, language.field_count as usize);
            let name_ptr = field_names[field_id as usize];
            if name_ptr.is_null() {
                return None;
            }
            CStr::from_ptr(name_ptr as *const c_char).to_str().ok()
        }
    }
}
pub struct ChildWalker<'a> {
    children: &'a [ParsedNode],
    index: usize,
}

impl<'a> ChildWalker<'a> {
    /// Moves the cursor to the first child. Returns `false` if there are no
    /// children.
    pub fn goto_first_child(&mut self) -> bool {
        self.index = 0;
        !self.children.is_empty()
    }

    /// Advances the cursor to the next sibling. Returns `false` if the cursor
    /// is already at the last child.
    pub fn goto_next_sibling(&mut self) -> bool {
        if self.index + 1 < self.children.len() {
            self.index += 1;
            true
        } else {
            false
        }
    }

    /// Returns the child node at the current cursor position.
    ///
    /// # Panics
    ///
    /// Panics if the cursor index is out of bounds (should not happen with
    /// normal usage of `goto_first_child` / `goto_next_sibling`).
    pub fn node(&self) -> &ParsedNode {
        &self.children[self.index]
    }
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

/// Release owned partial trees without recursing through a reduction chain.
fn drop_iteratively(entries: Vec<StackEntry>) {
    let mut pending = Vec::new();
    for entry in entries {
        pending.extend(entry.subtree);
        pending.extend(entry.pending);
    }
    while let Some(mut subtree) = pending.pop() {
        pending.append(&mut subtree.children);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_failed_generated_lexer_is_not_eof_for_either_eof_column() {
        static OBSERVED_LEN: std::sync::atomic::AtomicUsize =
            std::sync::atomic::AtomicUsize::new(0);
        unsafe extern "C" fn cannot_lex(state: *mut c_void, _: TSLexState) -> bool {
            let lexer = state.cast::<crate::lex::TsLexer>();
            #[repr(C)]
            struct View {
                input: *const u8,
                input_len: usize,
                pos: usize,
            }
            // SAFETY: the parser supplies its repr(C) input/position backing.
            let view = unsafe { &*((*lexer).data as *const View) };
            OBSERVED_LEN.store(view.input_len, std::sync::atomic::Ordering::SeqCst);
            false
        }
        static TABLE: [u16; 2] = [u16::MAX, u16::MAX];
        static METADATA: [u8; 2] = [0, 0];
        static ACTIONS: [TSParseAction; 1] = [TSParseAction {
            action_type: 0,
            extra: 0,
            child_count: 0,
            dynamic_precedence: 0,
            symbol: 0,
        }];
        for eof_symbol in [0, 1] {
            let names = Box::leak(Box::new([
                c"token".as_ptr().cast::<u8>(),
                c"end".as_ptr().cast::<u8>(),
            ]));
            let language = Box::leak(Box::new(TSLanguage {
                version: TREE_SITTER_LANGUAGE_VERSION,
                symbol_count: 2,
                alias_count: 0,
                token_count: 2,
                external_token_count: 0,
                state_count: 1,
                large_state_count: 1,
                production_id_count: 0,
                field_count: 0,
                max_alias_sequence_length: 0,
                production_id_map: std::ptr::null(),
                parse_table: TABLE.as_ptr(),
                small_parse_table: std::ptr::null(),
                small_parse_table_map: std::ptr::null(),
                parse_actions: ACTIONS.as_ptr(),
                symbol_names: names.as_ptr(),
                field_names: std::ptr::null(),
                field_map_slices: std::ptr::null(),
                field_map_entries: std::ptr::null(),
                symbol_metadata: METADATA.as_ptr(),
                public_symbol_map: std::ptr::null(),
                alias_map: std::ptr::null(),
                alias_sequences: std::ptr::null(),
                lex_modes: std::ptr::null(),
                lex_fn: Some(cannot_lex),
                keyword_lex_fn: None,
                keyword_capture_token: 0,
                external_scanner: ExternalScanner::default(),
                primary_state_ids: std::ptr::null(),
                production_lhs_index: std::ptr::null(),
                production_count: 0,
                eof_symbol,
                rules: std::ptr::null(),
                rule_count: 0,
            }));
            let mut parser = Parser::new();
            parser.set_language(language).unwrap();
            let result = parser.parse_string("λ");
            assert_eq!(
                result.errors.len(),
                1,
                "unlexable source cannot accept either column"
            );
            assert_eq!(result.errors[0].position, 0);
            assert_eq!(
                OBSERVED_LEN.load(std::sync::atomic::Ordering::SeqCst),
                2,
                "callback sees two source bytes, not an appended sentinel"
            );
            assert!(
                parser.parse_string("").errors.is_empty(),
                "physical EOF remains EOF"
            );
        }
    }

    #[test]
    fn test_invalid_token_after_valid_prefix_is_scalar_bounded_for_either_eof_column() {
        // #1174 acceptance: a *valid* generated prefix followed by an unknown
        // scalar must be classified as an invalid token of exact scalar width,
        // independent of the language's EOF column, and physical EOF must stay
        // a clean zero-width EOF token. `eof_symbol` is a table column, so a
        // non-zero column must not turn a real source scalar into EOF.
        //
        // The lexer below accepts `1` as token 1 and fails on any other byte,
        // which is the same generated-lexer shape that produced the original
        // fabricated EOF.
        unsafe extern "C" fn digit_lex(state: *mut c_void, _: TSLexState) -> bool {
            let lexer = state.cast::<crate::lex::TsLexer>();
            #[repr(C)]
            struct View {
                input: *const u8,
                input_len: usize,
                pos: usize,
            }
            // SAFETY: the parser supplies its repr(C) input/position backing.
            let view = unsafe { &*((*lexer).data as *const View) };
            if view.pos >= view.input_len || unsafe { *view.input.add(view.pos) } != b'1' {
                return false;
            }
            unsafe {
                (*lexer).result_symbol = 1;
                ((*lexer).advance)(lexer, false);
                ((*lexer).mark_end)(lexer);
            }
            true
        }
        static TABLE: [u16; 4] = [u16::MAX, 0, 0, 0];
        static METADATA: [u8; 4] = [0, 0, 0, 0];
        static ACTIONS: [TSParseAction; 1] = [TSParseAction {
            action_type: 0,
            extra: 0,
            child_count: 0,
            dynamic_precedence: 0,
            symbol: 0,
        }];

        // `11` is a valid prefix, then a two-byte and a four-byte scalar.
        let source = "11\u{03BB}\u{1F600}";
        // Token column 1 is a real token; the EOF column is either 0 or 2 so a
        // non-zero EOF column cannot be confused with that token.
        for eof_symbol in [0u16, 2] {
            let names = Box::leak(Box::new([
                c"token".as_ptr().cast::<u8>(),
                c"one".as_ptr().cast::<u8>(),
                c"end".as_ptr().cast::<u8>(),
                c"root".as_ptr().cast::<u8>(),
            ]));
            let language = Box::leak(Box::new(TSLanguage {
                version: TREE_SITTER_LANGUAGE_VERSION,
                symbol_count: 4,
                alias_count: 0,
                token_count: 3,
                external_token_count: 0,
                state_count: 1,
                large_state_count: 1,
                production_id_count: 0,
                field_count: 0,
                max_alias_sequence_length: 0,
                production_id_map: std::ptr::null(),
                parse_table: TABLE.as_ptr(),
                small_parse_table: std::ptr::null(),
                small_parse_table_map: std::ptr::null(),
                parse_actions: ACTIONS.as_ptr(),
                symbol_names: names.as_ptr(),
                field_names: std::ptr::null(),
                field_map_slices: std::ptr::null(),
                field_map_entries: std::ptr::null(),
                symbol_metadata: METADATA.as_ptr(),
                public_symbol_map: std::ptr::null(),
                alias_map: std::ptr::null(),
                alias_sequences: std::ptr::null(),
                lex_modes: std::ptr::null(),
                lex_fn: Some(digit_lex),
                keyword_lex_fn: None,
                keyword_capture_token: 0,
                external_scanner: ExternalScanner::default(),
                primary_state_ids: std::ptr::null(),
                production_lhs_index: std::ptr::null(),
                production_count: 0,
                eof_symbol,
                rules: std::ptr::null(),
                rule_count: 0,
            }));

            let mut parser = Parser::new();
            parser.set_language(language).unwrap();
            // Same sentinel-appended buffer the parse loop installs.
            parser.lexer = Some(Lexer {
                input: append_sentinel(source.as_bytes()),
                context: LexContext::GeneratedDriver,
                adjacency: Adjacency::new(language),
                position: 0,
                external: None,
            });

            for position in [0, 1] {
                let prefix = parser.lex_token(language, 0, position);
                assert!(
                    !prefix.is_invalid,
                    "eof column {eof_symbol}: `1` at {position} is a valid token"
                );
                assert_eq!(
                    (prefix.symbol, prefix.length),
                    (1, 1),
                    "eof column {eof_symbol}: `1` at {position}"
                );
            }

            let two_byte = parser.lex_token(language, 0, 2);
            assert!(
                two_byte.is_invalid,
                "eof column {eof_symbol}: two-byte scalar is not a token"
            );
            assert_eq!(
                two_byte.length, 2,
                "eof column {eof_symbol}: whole two-byte scalar"
            );

            let four_byte = parser.lex_token(language, 0, 4);
            assert!(
                four_byte.is_invalid,
                "eof column {eof_symbol}: four-byte scalar is not a token"
            );
            assert_eq!(
                four_byte.length, 4,
                "eof column {eof_symbol}: whole four-byte scalar"
            );

            let physical_eof = parser.lex_token(language, 0, source.len());
            assert!(
                !physical_eof.is_invalid,
                "eof column {eof_symbol}: physical EOF is not an invalid token"
            );
            assert_eq!(
                (physical_eof.symbol, physical_eof.length),
                (eof_symbol, 0),
                "eof column {eof_symbol}: zero-width EOF at the source boundary"
            );
        }
    }

    fn pack_field_map_entry(field_id: u16, child_index: u8, inherited: u8) -> [u16; 2] {
        let packed = (field_id as u32) | ((child_index as u32) << 16) | ((inherited as u32) << 24);
        [packed as u16, (packed >> 16) as u16]
    }

    #[test]
    fn test_parser_creation() {
        let parser = Parser::new();
        assert!(parser.language().is_none());
        assert_eq!(parser.timeout_micros, 0);
    }

    #[test]
    fn test_point_advance() {
        let point = Point { row: 0, column: 0 };
        let point = advance_point(point, b"hello");
        assert_eq!(point.row, 0);
        assert_eq!(point.column, 5);

        let point = advance_point(point, b"\nworld");
        assert_eq!(point.row, 1);
        assert_eq!(point.column, 5);
    }

    #[test]
    fn test_empty_parse() {
        let mut parser = Parser::new();
        let result = parser.parse_string("");
        assert!(result.root.is_none());
        assert!(!result.errors.is_empty());
    }

    #[test]
    fn test_parse_bytes_trailing_nul_not_equivalent_to_without() {
        // Parser-level regression: `parse_bytes(b"a\0")` must not tokenize
        // identically to `parse_bytes(b"a")`. Before the sentinel fix both
        // inputs stopped lexing after the `a` byte because the real trailing
        // NUL was mistaken for the EOF sentinel.
        static PARSE_ACTIONS: [TSParseAction; 10] = [
            TSParseAction {
                action_type: 0,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 1,
            },
            TSParseAction {
                action_type: 0,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 2,
            },
            TSParseAction {
                action_type: 0,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 3,
            },
            TSParseAction {
                action_type: 1,
                extra: 0,
                child_count: 1,
                dynamic_precedence: 0,
                symbol: 4,
            },
            TSParseAction {
                action_type: 1,
                extra: 0,
                child_count: 3,
                dynamic_precedence: 0,
                symbol: 5,
            },
            TSParseAction {
                action_type: 1,
                extra: 0,
                child_count: 3,
                dynamic_precedence: 0,
                symbol: 6,
            },
            TSParseAction {
                action_type: 2,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 0,
            },
            TSParseAction {
                action_type: 3,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 0,
            },
            TSParseAction {
                action_type: 0,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 0,
            },
            TSParseAction {
                action_type: 0,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 0,
            },
        ];
        static PARSE_TABLE: [u16; 100] = [0; 100];
        static SMALL_PARSE_TABLE: [u16; 100] = [0; 100];
        static SMALL_PARSE_TABLE_MAP: [u32; 10] = [0; 10];
        static LEX_MODES: [u32; 10] = [0; 10];
        static PRODUCTION_ID_MAP: [u16; 10] = [0; 10];

        static SYMBOL_NAME_EOF: &[u8] = b"end\0";
        static SYMBOL_NAME_DIGIT: &[u8] = b"digit\0";
        static SYMBOL_NAME_PLUS: &[u8] = b"+\0";
        static SYMBOL_NAME_MULTIPLY: &[u8] = b"*\0";
        static SYMBOL_NAME_NUMBER: &[u8] = b"number\0";
        static SYMBOL_NAME_ADDITION: &[u8] = b"addition\0";
        static SYMBOL_NAME_MULTIPLICATION: &[u8] = b"multiplication\0";

        #[repr(transparent)]
        struct SymbolNamesArray([*const u8; 7]);
        // SAFETY: the wrapped pointers are `&'static [u8]` literals; no
        // interior mutability is ever exposed through this type.
        unsafe impl Sync for SymbolNamesArray {}
        static SYMBOL_NAMES: SymbolNamesArray = SymbolNamesArray([
            SYMBOL_NAME_EOF.as_ptr(),
            SYMBOL_NAME_DIGIT.as_ptr(),
            SYMBOL_NAME_PLUS.as_ptr(),
            SYMBOL_NAME_MULTIPLY.as_ptr(),
            SYMBOL_NAME_NUMBER.as_ptr(),
            SYMBOL_NAME_ADDITION.as_ptr(),
            SYMBOL_NAME_MULTIPLICATION.as_ptr(),
        ]);
        static SYMBOL_METADATA: [u8; 7] = [0x01, 0x01, 0x01, 0x01, 0x03, 0x03, 0x03];

        static LANGUAGE: TSLanguage = TSLanguage {
            version: 15,
            symbol_count: 7,
            alias_count: 0,
            token_count: 4,
            external_token_count: 0,
            state_count: 10,
            large_state_count: 5,
            production_id_count: 3,
            field_count: 0,
            max_alias_sequence_length: 0,
            eof_symbol: 0,
            rules: std::ptr::null(),
            rule_count: 0,
            production_count: 3,
            production_lhs_index: std::ptr::null(),
            production_id_map: PRODUCTION_ID_MAP.as_ptr(),
            parse_table: PARSE_TABLE.as_ptr(),
            small_parse_table: SMALL_PARSE_TABLE.as_ptr(),
            small_parse_table_map: SMALL_PARSE_TABLE_MAP.as_ptr(),
            parse_actions: PARSE_ACTIONS.as_ptr(),
            symbol_names: SYMBOL_NAMES.0.as_ptr(),
            field_names: std::ptr::null(),
            field_map_slices: std::ptr::null(),
            field_map_entries: std::ptr::null(),
            symbol_metadata: SYMBOL_METADATA.as_ptr(),
            public_symbol_map: std::ptr::null(),
            alias_map: std::ptr::null(),
            alias_sequences: std::ptr::null(),
            lex_modes: LEX_MODES.as_ptr() as *const _,
            lex_fn: None,
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner::default(),
            primary_state_ids: std::ptr::null(),
        };

        let second_token = |source: &[u8]| {
            let mut parser = Parser::new();
            parser
                .set_language(&LANGUAGE)
                .expect("language should validate");
            parser.parse_bytes(source);
            let first = parser.lex_token(&LANGUAGE, 0, 0);
            assert_eq!(first.symbol, b'a' as u16);
            assert_eq!(first.length, 1);
            parser.lex_token(&LANGUAGE, 0, 1)
        };

        let without_nul = second_token(b"a");
        let with_trailing_nul = second_token(b"a\0");

        assert_eq!(
            without_nul.length, 0,
            "byte after `a` in b\"a\" must be the EOF sentinel, not content"
        );
        assert_eq!(
            with_trailing_nul.symbol, 0,
            "trailing NUL must be tokenized as symbol 0"
        );
        assert_eq!(with_trailing_nul.length, 1);
        assert_ne!(
            (without_nul.symbol, without_nul.length),
            (with_trailing_nul.symbol, with_trailing_nul.length),
            "parse(b\"a\\0\") must not be equivalent to parse(b\"a\")"
        );
    }

    #[test]
    fn test_parse_bytes_with_trailing_nul_appends_sentinel() {
        // Regression test for the trailing-NUL input-loss bug: `source` is
        // arbitrary bytes (not just UTF-8 text), so a real trailing 0x00
        // byte supplied by the caller must not be mistaken for the lexer's
        // own EOF sentinel. This exercises the real `Parser::parse_bytes`
        // entry point end-to-end (not just the `append_sentinel` helper in
        // isolation) to prove the invariant holds through the full call
        // path every EOF check in `lex_token` depends on.
        //
        // The language below mirrors the minimal arithmetic-expression
        // table used by `runtime/tests/test_pure_parser.rs::create_test_language`,
        // which is exercised end-to-end (including `lex_fn: None` fallback
        // lexing) by that file's existing passing tests. Null/undersized
        // tables here would make the real parse loop dereference garbage,
        // so this keeps every table non-null and consistently sized rather
        // than trimming it down to the bare minimum.
        static PARSE_ACTIONS: [TSParseAction; 10] = [
            TSParseAction {
                action_type: 0,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 1,
            },
            TSParseAction {
                action_type: 0,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 2,
            },
            TSParseAction {
                action_type: 0,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 3,
            },
            TSParseAction {
                action_type: 1,
                extra: 0,
                child_count: 1,
                dynamic_precedence: 0,
                symbol: 4,
            },
            TSParseAction {
                action_type: 1,
                extra: 0,
                child_count: 3,
                dynamic_precedence: 0,
                symbol: 5,
            },
            TSParseAction {
                action_type: 1,
                extra: 0,
                child_count: 3,
                dynamic_precedence: 0,
                symbol: 6,
            },
            TSParseAction {
                action_type: 2,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 0,
            },
            TSParseAction {
                action_type: 3,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 0,
            },
            TSParseAction {
                action_type: 0,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 0,
            },
            TSParseAction {
                action_type: 0,
                extra: 0,
                child_count: 0,
                dynamic_precedence: 0,
                symbol: 0,
            },
        ];
        static PARSE_TABLE: [u16; 100] = [0; 100];
        static SMALL_PARSE_TABLE: [u16; 100] = [0; 100];
        static SMALL_PARSE_TABLE_MAP: [u32; 10] = [0; 10];
        static LEX_MODES: [u32; 10] = [0; 10];
        static PRODUCTION_ID_MAP: [u16; 10] = [0; 10];

        static SYMBOL_NAME_EOF: &[u8] = b"end\0";
        static SYMBOL_NAME_DIGIT: &[u8] = b"digit\0";
        static SYMBOL_NAME_PLUS: &[u8] = b"+\0";
        static SYMBOL_NAME_MULTIPLY: &[u8] = b"*\0";
        static SYMBOL_NAME_NUMBER: &[u8] = b"number\0";
        static SYMBOL_NAME_ADDITION: &[u8] = b"addition\0";
        static SYMBOL_NAME_MULTIPLICATION: &[u8] = b"multiplication\0";

        #[repr(transparent)]
        struct SymbolNamesArray([*const u8; 7]);
        // SAFETY: the wrapped pointers are `&'static [u8]` literals; no
        // interior mutability is ever exposed through this type.
        unsafe impl Sync for SymbolNamesArray {}
        static SYMBOL_NAMES: SymbolNamesArray = SymbolNamesArray([
            SYMBOL_NAME_EOF.as_ptr(),
            SYMBOL_NAME_DIGIT.as_ptr(),
            SYMBOL_NAME_PLUS.as_ptr(),
            SYMBOL_NAME_MULTIPLY.as_ptr(),
            SYMBOL_NAME_NUMBER.as_ptr(),
            SYMBOL_NAME_ADDITION.as_ptr(),
            SYMBOL_NAME_MULTIPLICATION.as_ptr(),
        ]);
        static SYMBOL_METADATA: [u8; 7] = [0x01, 0x01, 0x01, 0x01, 0x03, 0x03, 0x03];

        static LANGUAGE: TSLanguage = TSLanguage {
            version: 15,
            symbol_count: 7,
            alias_count: 0,
            token_count: 4,
            external_token_count: 0,
            state_count: 10,
            large_state_count: 5,
            production_id_count: 3,
            field_count: 0,
            max_alias_sequence_length: 0,
            eof_symbol: 0,
            rules: std::ptr::null(),
            rule_count: 0,
            production_count: 3,
            production_lhs_index: std::ptr::null(),
            production_id_map: PRODUCTION_ID_MAP.as_ptr(),
            parse_table: PARSE_TABLE.as_ptr(),
            small_parse_table: SMALL_PARSE_TABLE.as_ptr(),
            small_parse_table_map: SMALL_PARSE_TABLE_MAP.as_ptr(),
            parse_actions: PARSE_ACTIONS.as_ptr(),
            symbol_names: SYMBOL_NAMES.0.as_ptr(),
            field_names: std::ptr::null(),
            field_map_slices: std::ptr::null(),
            field_map_entries: std::ptr::null(),
            symbol_metadata: SYMBOL_METADATA.as_ptr(),
            public_symbol_map: std::ptr::null(),
            alias_map: std::ptr::null(),
            alias_sequences: std::ptr::null(),
            lex_modes: LEX_MODES.as_ptr() as *const _,
            lex_fn: None,
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner::default(),
            primary_state_ids: std::ptr::null(),
        };

        let mut parser = Parser::new();
        parser
            .set_language(&LANGUAGE)
            .expect("minimal language should validate");

        let source: &[u8] = b"a\0";
        parser.parse_bytes(source);

        let lexer_input_len = parser
            .lexer
            .as_ref()
            .expect("parse_bytes initializes the lexer")
            .input
            .len();
        assert_eq!(
            lexer_input_len,
            source.len() + 1,
            "a real trailing NUL byte in `source` must not be mistaken for the lexer's EOF sentinel"
        );
    }

    #[test]
    fn test_get_goto_handles_missing_entries() {
        // Minimal language with a single token and no goto entries.
        static PARSE_TABLE: [u16; 1] = [0];
        static SMALL_PARSE_TABLE: [u16; 1] = [0];
        static SMALL_PARSE_TABLE_MAP: [u32; 1] = [0];
        static LANGUAGE: TSLanguage = TSLanguage {
            version: TREE_SITTER_LANGUAGE_VERSION,
            symbol_count: 1,
            alias_count: 0,
            token_count: 1,
            external_token_count: 0,
            state_count: 1,
            large_state_count: 1,
            production_id_count: 0,
            field_count: 0,
            max_alias_sequence_length: 0,
            production_id_map: std::ptr::null(),
            parse_table: PARSE_TABLE.as_ptr(),
            small_parse_table: SMALL_PARSE_TABLE.as_ptr(),
            small_parse_table_map: SMALL_PARSE_TABLE_MAP.as_ptr(),
            parse_actions: std::ptr::null(),
            symbol_names: std::ptr::null(),
            field_names: std::ptr::null(),
            field_map_slices: std::ptr::null(),
            field_map_entries: std::ptr::null(),
            symbol_metadata: std::ptr::null(),
            public_symbol_map: std::ptr::null(),
            alias_map: std::ptr::null(),
            alias_sequences: std::ptr::null(),
            lex_modes: std::ptr::null(),
            lex_fn: None,
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner::default(),
            primary_state_ids: std::ptr::null(),
            production_lhs_index: std::ptr::null(),
            production_count: 0,
            eof_symbol: 0,
            rules: std::ptr::null(),
            rule_count: 0,
        };

        let parser = Parser::new();

        // Symbol 0 is a token; there is no goto entry. The helper should
        // return None instead of panicking.
        assert!(parser.get_goto(&LANGUAGE, 0, 0).is_none());
    }

    #[test]
    fn test_get_goto_state_returns_zero_when_missing() {
        // Language with one token and one non-terminal but no goto entries.
        static PARSE_TABLE: [u16; 2] = [0, 0];
        static SMALL_PARSE_TABLE: [u16; 1] = [0];
        static SMALL_PARSE_TABLE_MAP: [u32; 1] = [0];
        static LEX_MODES: [TSLexState; 1] = [TSLexState {
            lex_state: 0,
            external_lex_state: 0,
        }];
        static LANGUAGE: TSLanguage = TSLanguage {
            version: TREE_SITTER_LANGUAGE_VERSION,
            symbol_count: 2,
            alias_count: 0,
            token_count: 1,
            external_token_count: 0,
            state_count: 1,
            large_state_count: 1,
            production_id_count: 0,
            field_count: 0,
            max_alias_sequence_length: 0,
            production_id_map: std::ptr::null(),
            parse_table: PARSE_TABLE.as_ptr(),
            small_parse_table: SMALL_PARSE_TABLE.as_ptr(),
            small_parse_table_map: SMALL_PARSE_TABLE_MAP.as_ptr(),
            parse_actions: std::ptr::null(),
            symbol_names: std::ptr::null(),
            field_names: std::ptr::null(),
            field_map_slices: std::ptr::null(),
            field_map_entries: std::ptr::null(),
            symbol_metadata: std::ptr::null(),
            public_symbol_map: std::ptr::null(),
            alias_map: std::ptr::null(),
            alias_sequences: std::ptr::null(),
            lex_modes: LEX_MODES.as_ptr(),
            lex_fn: None,
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner::default(),
            primary_state_ids: std::ptr::null(),
            production_lhs_index: std::ptr::null(),
            production_count: 0,
            eof_symbol: 0,
            rules: std::ptr::null(),
            rule_count: 0,
        };

        let parser = Parser::new();
        // Symbol 1 is the lone non-terminal; with no table entry this should return 0.
        assert_eq!(parser.get_goto_state(&LANGUAGE, 0, 1), 0);
    }

    #[test]
    fn test_assign_field_ids_for_production_preserves_named_fields() {
        let entry_first = pack_field_map_entry(1, 0, 0);
        let entry_second = pack_field_map_entry(2, 1, 0);
        let field_map_entries = [
            entry_first[0],
            entry_first[1],
            entry_second[0],
            entry_second[1],
        ];
        // production 0 -> empty; production 1 -> two entries from offset 0
        let field_map_slices = [0u16, 0u16, 0u16, 2u16];
        let language = TSLanguage {
            version: TREE_SITTER_LANGUAGE_VERSION,
            symbol_count: 2,
            alias_count: 0,
            token_count: 1,
            external_token_count: 0,
            state_count: 1,
            large_state_count: 1,
            production_id_count: 2,
            field_count: 3,
            max_alias_sequence_length: 0,
            production_id_map: std::ptr::null(),
            parse_table: std::ptr::null(),
            small_parse_table: std::ptr::null(),
            small_parse_table_map: std::ptr::null(),
            parse_actions: std::ptr::null(),
            symbol_names: std::ptr::null(),
            field_names: std::ptr::null(),
            field_map_slices: field_map_slices.as_ptr(),
            field_map_entries: field_map_entries.as_ptr(),
            symbol_metadata: std::ptr::null(),
            public_symbol_map: std::ptr::null(),
            alias_map: std::ptr::null(),
            alias_sequences: std::ptr::null(),
            lex_modes: std::ptr::null(),
            lex_fn: None,
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner::default(),
            primary_state_ids: std::ptr::null(),
            production_lhs_index: std::ptr::null(),
            production_count: 0,
            eof_symbol: 0,
            rules: std::ptr::null(),
            rule_count: 0,
        };
        let mut children = vec![
            Subtree {
                symbol: 1,
                children: vec![],
                start_byte: 0,
                end_byte: 1,
                start_point: Point { row: 0, column: 0 },
                end_point: Point { row: 0, column: 1 },
                is_extra: false,
                is_error: false,
                is_missing: false,
                display_alias: None,
                field_id: None,
                promoted_from: None,
                reuse: None,
            },
            Subtree {
                symbol: 1,
                children: vec![],
                start_byte: 1,
                end_byte: 2,
                start_point: Point { row: 0, column: 1 },
                end_point: Point { row: 0, column: 2 },
                is_extra: false,
                is_error: false,
                is_missing: false,
                display_alias: None,
                field_id: None,
                promoted_from: None,
                reuse: None,
            },
        ];

        Parser::new().assign_field_ids_for_production(&language, 1, &mut children);
        assert_eq!(children[0].field_id, Some(1));
        assert_eq!(children[1].field_id, Some(2));
    }

    #[test]
    fn test_assign_field_ids_for_production_accepts_zero_based_production_index() {
        let entry = pack_field_map_entry(1, 0, 0);
        let field_map_entries = [entry[0], entry[1]];
        let field_map_slices = [0u16, 1u16, 0u16, 0u16];
        let language = TSLanguage {
            version: TREE_SITTER_LANGUAGE_VERSION,
            symbol_count: 2,
            alias_count: 0,
            token_count: 1,
            external_token_count: 0,
            state_count: 1,
            large_state_count: 1,
            production_id_count: 2,
            field_count: 2,
            max_alias_sequence_length: 0,
            production_id_map: std::ptr::null(),
            parse_table: std::ptr::null(),
            small_parse_table: std::ptr::null(),
            small_parse_table_map: std::ptr::null(),
            parse_actions: std::ptr::null(),
            symbol_names: std::ptr::null(),
            field_names: std::ptr::null(),
            field_map_slices: field_map_slices.as_ptr(),
            field_map_entries: field_map_entries.as_ptr(),
            symbol_metadata: std::ptr::null(),
            public_symbol_map: std::ptr::null(),
            alias_map: std::ptr::null(),
            alias_sequences: std::ptr::null(),
            lex_modes: std::ptr::null(),
            lex_fn: None,
            keyword_lex_fn: None,
            keyword_capture_token: 0,
            external_scanner: ExternalScanner::default(),
            primary_state_ids: std::ptr::null(),
            production_lhs_index: std::ptr::null(),
            production_count: 0,
            eof_symbol: 0,
            rules: std::ptr::null(),
            rule_count: 0,
        };
        let mut children = vec![Subtree {
            symbol: 1,
            children: vec![],
            start_byte: 0,
            end_byte: 1,
            start_point: Point { row: 0, column: 0 },
            end_point: Point { row: 0, column: 1 },
            is_extra: false,
            is_error: false,
            is_missing: false,
            display_alias: None,
            field_id: None,
            promoted_from: None,
            reuse: None,
        }];

        Parser::new().assign_field_ids_for_production(&language, 0, &mut children);
        assert_eq!(children[0].field_id, Some(1));

        // The only child of a hidden rule keeps the field it has there.
        let mut inner = children.remove(0);
        inner.field_id = Some(0);
        inner.promoted_from = Some(7);
        let mut children = [inner];
        let restored = Parser::new().assign_field_ids_for_production(&language, 0, &mut children);
        let [hidden] = &children;
        assert_eq!((restored, hidden.symbol, hidden.field_id), (1, 7, Some(1)));
        assert_eq!((hidden.start_byte, hidden.end_byte), (0, 1));
        let [inner] = hidden.children.as_slice() else {
            panic!("one child expected");
        };
        assert_eq!((inner.symbol, inner.field_id), (1, Some(0)));
    }
}
