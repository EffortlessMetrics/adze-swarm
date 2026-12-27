//! Experimental incremental parsing of a complete GLR token stream.
//!
//! The cache belongs to one parser. Edits that keep all token kinds and byte
//! spans share the entire immutable forest, including its alternatives. After
//! any other edit the parser resumes from its state shortly before the first
//! token that changed, so it processes that token and everything after it.
//! Check [`IncrementalGLRParser::last_parse_status`] for a full reparse when
//! the first token changed or the previous parse cannot be used.
//!
//! This adapter is separate from generated document parsing.
#![cfg_attr(feature = "strict_docs", allow(missing_docs))]

use crate::glr_parser::{Checkpoint, GLRParser};
use crate::subtree::Subtree;
use adze_glr_core::ParseTable;
use adze_ir::{Grammar, RuleId, SymbolId};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Simple edit descriptor for byte-based edits
#[derive(Debug, Clone)]
pub struct Edit {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
}

impl Edit {
    pub fn new(start_byte: usize, old_end_byte: usize, new_end_byte: usize) -> Self {
        Edit {
            start_byte,
            old_end_byte,
            new_end_byte,
        }
    }

    /// Convenience helper for byte-range edits (start..old_end replaced by start..new_end).
    /// Useful in benches/tests so they don't need to know additional internal fields.
    pub fn bytes(start: usize, old_end: usize, new_end: usize) -> Self {
        Self {
            start_byte: start,
            old_end_byte: old_end,
            new_end_byte: new_end,
        }
    }
}

/// Global counter for tracking subtree reuses (for testing)
pub static SUBTREE_REUSE_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Reset the reuse counter (for testing)
pub fn reset_reuse_counter() {
    SUBTREE_REUSE_COUNT.store(0, Ordering::SeqCst);
}

/// Get the current reuse count (for testing)
pub fn get_reuse_count() -> usize {
    SUBTREE_REUSE_COUNT.load(Ordering::SeqCst)
}

/// Test-visible status for the most recent incremental parse attempt.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IncrementalParseStatus {
    /// True when incremental parsing explicitly fell back to a full reparse.
    pub full_reparse_fallback: bool,
    /// Terminals of one derivation that were not parsed again, counted once
    /// across forks.
    pub reused_node_count: usize,
    /// Invalidated byte ranges derived from incoming edits.
    pub invalidated_ranges: Vec<Range<usize>>,
    /// Optional machine-readable reason for fallback.
    pub fallback_reason: Option<&'static str>,
}

/// Helper function to tokenize source code for arithmetic grammar
#[allow(dead_code)]
fn tokenize_source(source: &[u8], _grammar: &Grammar) -> Vec<GLRToken> {
    // Basic tokenization for arithmetic expressions
    let mut tokens = Vec::new();
    let mut position = 0;

    while position < source.len() {
        // Skip whitespace
        while position < source.len() && source[position].is_ascii_whitespace() {
            position += 1;
        }

        if position >= source.len() {
            break;
        }

        let start = position;

        // Number
        if source[position].is_ascii_digit() {
            while position < source.len() && source[position].is_ascii_digit() {
                position += 1;
            }
            tokens.push(GLRToken {
                symbol: SymbolId(1), // number
                text: source[start..position].to_vec(),
                start_byte: start,
                end_byte: position,
            });
        }
        // Plus
        else if source[position] == b'+' {
            position += 1;
            tokens.push(GLRToken {
                symbol: SymbolId(2), // plus
                text: vec![b'+'],
                start_byte: start,
                end_byte: position,
            });
        }
        // Mult
        else if source[position] == b'*' {
            position += 1;
            tokens.push(GLRToken {
                symbol: SymbolId(3), // mult
                text: vec![b'*'],
                start_byte: start,
                end_byte: position,
            });
        }
        // Minus
        else if source[position] == b'-' {
            position += 1;
            tokens.push(GLRToken {
                symbol: SymbolId(2), // treating as plus for simplicity
                text: vec![b'-'],
                start_byte: start,
                end_byte: position,
            });
        }
        // Left paren
        else if source[position] == b'(' {
            position += 1;
            tokens.push(GLRToken {
                symbol: SymbolId(4), // lparen
                text: vec![b'('],
                start_byte: start,
                end_byte: position,
            });
        }
        // Right paren
        else if source[position] == b')' {
            position += 1;
            tokens.push(GLRToken {
                symbol: SymbolId(5), // rparen
                text: vec![b')'],
                start_byte: start,
                end_byte: position,
            });
        }
        // Unknown - skip
        else {
            position += 1;
        }
    }

    tokens
}

/// Experimental reparse hook for the `parser_v4` tree substrate.
///
/// This helper is not selected by generated parser dispatch. It currently
/// returns `None` rather than performing incremental reuse.
pub fn reparse<'arena>(
    #[cfg_attr(not(feature = "incremental_glr"), allow(unused_variables))] grammar: &Grammar,
    #[cfg_attr(not(feature = "incremental_glr"), allow(unused_variables))] table: &ParseTable,
    #[cfg_attr(not(feature = "incremental_glr"), allow(unused_variables))] source: &[u8],
    #[cfg_attr(not(feature = "incremental_glr"), allow(unused_variables))]
    old_tree: &crate::parser_v4::Tree<'arena>,
    #[cfg_attr(not(feature = "incremental_glr"), allow(unused_variables))]
    edit: &crate::pure_incremental::Edit,
) -> Option<crate::parser_v4::Tree<'arena>> {
    let _ = (grammar, table, source, old_tree, edit);

    // Only enable incremental parsing if the feature is enabled
    #[cfg(feature = "incremental_glr")]
    {
        None
    }

    #[cfg(not(feature = "incremental_glr"))]
    {
        // Feature not enabled, return None to trigger fresh parse
        None
    }
}

#[derive(Debug, Clone)]
pub struct GLREdit {
    /// Byte range in the old input that was replaced
    pub old_range: Range<usize>,
    /// New text that replaces the old range
    pub new_text: Vec<u8>,
    /// Token range affected by the edit in OLD token stream
    pub old_token_range: Range<usize>,
    /// New tokens that replace the old token range
    pub new_tokens: Vec<GLRToken>,
    /// Complete old token stream (for finding reusable regions)
    pub old_tokens: Vec<GLRToken>,
    /// Old forest for subtree reuse
    pub old_forest: Option<Arc<ForestNode>>,
}

/// A token with position information
#[derive(Debug, Clone)]
pub struct GLRToken {
    pub symbol: SymbolId,
    pub text: Vec<u8>,
    pub start_byte: usize,
    pub end_byte: usize,
}

/// A parse forest node that tracks multiple interpretations
#[derive(Debug, Clone)]
pub struct ForestNode {
    /// The symbol at this node
    pub symbol: SymbolId,
    /// Alternative parse trees for this node (one per fork)
    pub alternatives: Vec<ForkAlternative>,
    /// Byte range in the input
    pub byte_range: Range<usize>,
    /// Token range in the input
    pub token_range: Range<usize>,
    /// Cached subtree (if this node can be reused)
    pub cached_subtree: Option<Arc<Subtree>>,
}

impl ForestNode {
    /// Check if this node's byte range overlaps with an edit
    pub fn overlaps_edit(&self, edit_range: &Range<usize>) -> bool {
        self.byte_range.start < edit_range.end && self.byte_range.end > edit_range.start
    }

    /// Check if this node's byte range overlaps with the given range
    pub fn overlaps(&self, other: &Range<usize>) -> bool {
        self.byte_range.start < other.end && self.byte_range.end > other.start
    }

    /// Find reusable subtrees that don't overlap the edit
    /// GLR-compatible implementation that collects valid subtrees for post-parse reuse
    pub fn find_reusable_subtrees(&self, edit_range: &Range<usize>) -> Vec<Arc<ForestNode>> {
        let mut reusable = Vec::new();

        // Only collect subtrees that are completely outside the edit range
        // This conservative approach ensures GLR forking compatibility
        for alternative in &self.alternatives {
            if !self.overlaps_edit(edit_range) {
                // Check all children in this alternative
                for child in &alternative.children {
                    if !child.overlaps(edit_range) {
                        // This child is completely unaffected by the edit
                        reusable.push(child.clone());
                    }
                }
            }
        }

        reusable
    }
}

// Free descendants in a loop. The derived drop uses a call frame per level.
impl Drop for ForestNode {
    fn drop(&mut self) {
        let mut pending = std::mem::take(&mut self.alternatives);
        while let Some(alternative) = pending.pop() {
            for child in alternative.children {
                if let Some(mut node) = Arc::into_inner(child) {
                    pending.append(&mut node.alternatives);
                }
            }
        }
    }
}

/// An alternative parse for a forest node
#[derive(Debug, Clone)]
pub struct ForkAlternative {
    /// The fork ID this alternative belongs to
    pub fork_id: usize,
    /// The rule used (if any)
    pub rule_id: Option<RuleId>,
    /// Children for this interpretation
    pub children: Vec<Arc<ForestNode>>,
    /// The subtree for this alternative
    pub subtree: Arc<Subtree>,
}

/// Compares token prefixes and suffixes. Matching chunks alone cannot
/// prove that joining the corresponding subtrees is safe.
#[derive(Debug)]
pub struct ChunkIdentifier {
    /// The previous forest for potential reuse
    #[allow(dead_code)]
    previous_forest: Option<Arc<ForestNode>>,
    /// Byte range of the edit
    edit_range: Range<usize>,
}

impl ChunkIdentifier {
    pub fn new(previous_forest: Option<Arc<ForestNode>>, edit: &GLREdit) -> Self {
        let edit_range = edit.old_range.clone();
        Self {
            previous_forest,
            edit_range,
        }
    }

    /// Find the largest unchanged prefix tokens before the edit
    pub fn find_prefix_boundary(&self, old_tokens: &[GLRToken], new_tokens: &[GLRToken]) -> usize {
        let mut prefix_len = 0;
        for (old_tok, new_tok) in old_tokens.iter().zip(new_tokens.iter()) {
            // Stop at the first token that overlaps or comes after the edit
            if old_tok.end_byte > self.edit_range.start {
                break;
            }
            // Tokens must match exactly
            if old_tok.symbol != new_tok.symbol || old_tok.text != new_tok.text {
                break;
            }
            prefix_len += 1;
        }
        prefix_len
    }

    /// Find the largest unchanged suffix tokens after the edit  
    pub fn find_suffix_boundary(
        &self,
        old_tokens: &[GLRToken],
        new_tokens: &[GLRToken],
        edit_delta: isize,
    ) -> usize {
        let mut suffix_len = 0;
        let old_iter = old_tokens.iter().rev();
        let new_iter = new_tokens.iter().rev();

        for (old_tok, new_tok) in old_iter.zip(new_iter) {
            // Stop at the first token that overlaps or comes before the edit
            if old_tok.start_byte < self.edit_range.end {
                break;
            }
            // Account for byte position shifts due to the edit
            let adjusted_new_start = (new_tok.start_byte as isize - edit_delta) as usize;
            if old_tok.start_byte != adjusted_new_start {
                break;
            }
            // Tokens must match exactly
            if old_tok.symbol != new_tok.symbol || old_tok.text != new_tok.text {
                break;
            }
            suffix_len += 1;
        }
        suffix_len
    }
}

const TOKEN_LAYOUT_CHANGED: &str = "token_layout_changed";

/// All of a token that the fixed-token parser depends on.
type TokenKey = (SymbolId, Range<usize>);

/// Parser states along the previous token stream.
struct Trail {
    /// Tokens processed before each checkpoint, in ascending order.
    checkpoints: Vec<(usize, Checkpoint)>,
    /// Tokens between checkpoints.
    interval: usize,
    tokens: Vec<TokenKey>,
}

impl Trail {
    /// A deep stack makes each checkpoint proportional to the input, so their
    /// number is bounded and their spacing grows instead.
    const MAX_CHECKPOINTS: usize = 64;

    fn new() -> Self {
        Self {
            checkpoints: Vec::new(),
            interval: 1,
            tokens: Vec::new(),
        }
    }

    /// Forget everything from the first changed token on. Returns how many
    /// tokens need no processing, after moving `engine` to that point.
    fn rewind(&mut self, tokens: &[GLRToken], engine: &mut GLRParser) -> usize {
        let same = self
            .tokens
            .iter()
            .zip(tokens)
            .take_while(|((symbol, span), token)| {
                *symbol == token.symbol
                    && span.start == token.start_byte
                    && span.end == token.end_byte
            })
            .count();
        let kept = self.checkpoints.partition_point(|(at, _)| *at <= same);
        self.checkpoints.truncate(kept);
        let Some((at, checkpoint)) = self.checkpoints.last() else {
            return 0;
        };
        engine.resume(checkpoint);
        self.tokens.truncate(*at);
        *at
    }

    fn record(&mut self, processed: usize, engine: &GLRParser) {
        if processed == 0 || !processed.is_multiple_of(self.interval) {
            return;
        }
        if self
            .checkpoints
            .last()
            .is_some_and(|(at, _)| *at >= processed)
        {
            return;
        }
        if self.checkpoints.len() == Self::MAX_CHECKPOINTS {
            self.interval *= 2;
            let interval = self.interval;
            self.checkpoints
                .retain(|(at, _)| at.is_multiple_of(interval));
            if !processed.is_multiple_of(interval) {
                return;
            }
        }
        self.checkpoints.push((processed, engine.checkpoint()));
    }
}

/// GLR-aware incremental parser
pub struct IncrementalGLRParser {
    engine: GLRParser,
    /// The state before any token.
    start: Checkpoint,
    table: ParseTable,
    trail: Trail,
    previous_forest: Option<Arc<ForestNode>>,
    layout: Option<Vec<(SymbolId, Range<usize>)>>,
    last_parse_status: IncrementalParseStatus,
}

/// Tracks fork relationships and dependencies
#[derive(Debug)]
struct ForkTracker {
    /// Maps fork IDs to their parent forks
    fork_parents: HashMap<usize, usize>,
    /// Maps fork IDs to their merge points
    #[allow(dead_code)]
    fork_merges: HashMap<usize, Vec<usize>>,
    /// Active fork IDs
    active_forks: HashSet<usize>,
    /// Next fork ID to assign
    next_fork_id: usize,
}

impl ForkTracker {
    pub(crate) fn new() -> Self {
        Self {
            fork_parents: HashMap::new(),
            fork_merges: HashMap::new(),
            active_forks: HashSet::new(),
            next_fork_id: 0,
        }
    }

    /// Create a new fork from a parent
    pub(crate) fn create_fork(&mut self, parent: Option<usize>) -> usize {
        let fork_id = self.next_fork_id;
        self.next_fork_id += 1;

        if let Some(parent_id) = parent {
            self.fork_parents.insert(fork_id, parent_id);
        }

        self.active_forks.insert(fork_id);
        fork_id
    }

    /// Record a fork merge
    #[allow(dead_code)]
    pub(crate) fn merge_forks(&mut self, fork1: usize, fork2: usize, merge_point: usize) {
        self.fork_merges.entry(fork1).or_default().push(merge_point);
        self.fork_merges.entry(fork2).or_default().push(merge_point);
    }

    /// Get all forks affected by an edit
    #[allow(dead_code)]
    pub(crate) fn get_affected_forks(&self, _edit: &GLREdit) -> HashSet<usize> {
        // For now, conservatively mark all active forks as potentially affected
        self.active_forks.clone()
    }
}

impl IncrementalGLRParser {
    /// Create a parser with no previous parse.
    pub fn new(grammar: Grammar, table: ParseTable) -> Self {
        Self::new_with_forest(grammar, table, None)
    }

    /// Supply a previous forest. Its grammar and original token stream cannot
    /// be verified here, so the first edit still needs a full parse.
    pub fn new_with_forest(
        grammar: Grammar,
        table: ParseTable,
        previous_forest: Option<Arc<ForestNode>>,
    ) -> Self {
        let engine = GLRParser::new(table.clone(), grammar);
        Self {
            start: engine.checkpoint(),
            engine,
            table,
            trail: Trail::new(),
            previous_forest,
            layout: None,
            last_parse_status: IncrementalParseStatus::default(),
        }
    }

    /// Return status for the most recent incremental parse attempt.
    pub fn last_parse_status(&self) -> &IncrementalParseStatus {
        &self.last_parse_status
    }

    /// Parse the complete new token stream. Edit ranges refer to the old input.
    ///
    /// With edits, reuse an immutable forest only when this parser has already
    /// parsed exactly the same token kinds and byte positions. A change in
    /// spelling alone cannot affect the fixed-token parser, which only uses
    /// the length of each UTF-8 token text. After any other edit, keep the
    /// parser state from before the first changed token. When no token can be
    /// kept, take a full parse and record a fallback. The status describes an
    /// attempt that returns an error in the same way, but nothing from it can
    /// be reused later.
    pub fn parse_incremental(
        &mut self,
        tokens: &[GLRToken],
        edits: &[GLREdit],
    ) -> Result<Arc<ForestNode>, String> {
        self.last_parse_status = IncrementalParseStatus {
            invalidated_ranges: edits.iter().map(|edit| edit.old_range.clone()).collect(),
            ..Default::default()
        };

        let mut resumable = false;
        if edits.is_empty() {
            self.last_parse_status.fallback_reason = Some("fresh_parse_no_edits");
        } else {
            match self.try_reuse(tokens, edits) {
                Ok(forest) => {
                    // The cached layout was checked against every terminal in
                    // one derivation. Count each terminal once across forks.
                    self.last_parse_status.reused_node_count = tokens.len();
                    SUBTREE_REUSE_COUNT.fetch_add(tokens.len(), Ordering::SeqCst);
                    return Ok(forest);
                }
                Err(reason) => {
                    resumable = reason == TOKEN_LAYOUT_CHANGED;
                    self.last_parse_status.full_reparse_fallback = true;
                    self.last_parse_status.fallback_reason = Some(reason);
                }
            }
        }

        // Never let a failed attempt leave a reusable prior snapshot.
        self.previous_forest = None;
        self.layout = None;
        let mut trail = std::mem::replace(&mut self.trail, Trail::new());
        if !resumable {
            trail = Trail::new();
        }
        validate_tokens(tokens)?;
        let kept = trail.rewind(tokens, &mut self.engine);
        if kept == 0 {
            trail = Trail::new();
            self.engine.resume(&self.start);
        }
        // The kept tokens saved work even if a later token fails.
        if kept > 0 {
            self.last_parse_status.full_reparse_fallback = false;
            self.last_parse_status.fallback_reason = None;
            self.last_parse_status.reused_node_count = kept;
            SUBTREE_REUSE_COUNT.fetch_add(kept, Ordering::SeqCst);
        }
        let forest = self.parse_from(tokens, kept, &mut trail)?;
        self.trail = trail;
        self.layout = terminal_layout(&forest, tokens, &self.table);
        self.previous_forest = Some(Arc::clone(&forest));
        Ok(forest)
    }

    fn try_reuse(
        &self,
        tokens: &[GLRToken],
        edits: &[GLREdit],
    ) -> Result<Arc<ForestNode>, &'static str> {
        let Some(forest) = self.previous_forest.as_ref() else {
            return if edits.iter().any(|e| e.old_forest.is_some()) {
                Err("unverified_old_forest")
            } else {
                Err("missing_old_forest")
            };
        };
        let layout = self.layout.as_ref().ok_or("unverified_old_forest")?;
        if edits
            .iter()
            .filter_map(|edit| edit.old_forest.as_ref())
            .any(|old| !Arc::ptr_eq(old, forest))
        {
            return Err("unverified_old_forest");
        }
        if layout.len() != tokens.len()
            || !layout.iter().zip(tokens).all(|((symbol, span), token)| {
                *symbol == token.symbol
                    && span.start == token.start_byte
                    && span.end == token.end_byte
                    && span.len() == token.text.len()
            })
        {
            return Err(TOKEN_LAYOUT_CHANGED);
        }
        if tokens.iter().any(|t| std::str::from_utf8(&t.text).is_err()) {
            return Err("invalid_token_text");
        }
        Ok(Arc::clone(forest))
    }

    /// Process `tokens` after the first `kept`, which the engine has seen.
    fn parse_from(
        &mut self,
        tokens: &[GLRToken],
        kept: usize,
        trail: &mut Trail,
    ) -> Result<Arc<ForestNode>, String> {
        let parser = &mut self.engine;
        for (index, token) in tokens.iter().enumerate().skip(kept) {
            trail.record(index, parser);
            let text = token_text(token)?;
            parser.process_token(token.symbol, text, token.start_byte);
            let key = (token.symbol, token.start_byte..token.end_byte);
            trail.tokens.push(key);
        }
        trail.record(tokens.len(), parser);
        parser.process_eof(tokens.last().map_or(0, |token| token.end_byte));
        let trees = parser
            .finish_all_alternatives()
            .map_err(|e| format!("Parse error: {e}"))?;
        let first = trees
            .first()
            .ok_or("Parse failed to produce any parse alternatives")?;
        let mut forks = ForkTracker::new();
        let initial = forks.create_fork(None);
        if trees.len() == 1 {
            return Ok(forest_from_subtree(first, initial, tokens));
        }
        let alternatives = trees
            .iter()
            .map(|tree| {
                let fork_id = forks.create_fork(Some(initial));
                ForkAlternative {
                    fork_id,
                    rule_id: None,
                    children: vec![forest_from_subtree(tree, fork_id, tokens)],
                    subtree: Arc::clone(tree),
                }
            })
            .collect();
        Ok(Arc::new(ForestNode {
            symbol: first.node.symbol_id,
            alternatives,
            byte_range: first.node.byte_range.clone(),
            token_range: 0..tokens.len(),
            cached_subtree: None,
        }))
    }
}

fn token_text(token: &GLRToken) -> Result<&str, String> {
    std::str::from_utf8(&token.text)
        .map_err(|e| format!("Invalid UTF-8 in token at byte {}: {e}", token.start_byte))
}

fn validate_tokens(tokens: &[GLRToken]) -> Result<(), String> {
    let mut total_bytes = 0;
    for token in tokens {
        let text = token_text(token)?;
        if token.start_byte < total_bytes
            || token.start_byte.checked_add(text.len()) != Some(token.end_byte)
        {
            return Err(format!("Invalid token range at byte {}", token.start_byte));
        }
        total_bytes = token.end_byte;
    }
    Ok(())
}

// The fixed-token GLR parser stores symbols and ranges, never token text.
// Bind the reuse key to this parser's actual result, not caller-supplied
// old tokens or fragments of a previous forest.
fn terminal_layout(
    forest: &ForestNode,
    tokens: &[GLRToken],
    table: &ParseTable,
) -> Option<Vec<(SymbolId, Range<usize>)>> {
    let mut layout = Vec::with_capacity(tokens.len());
    let empty_rules = std::cell::OnceCell::new();
    let mut stack = vec![forest];
    while let Some(node) = stack.pop() {
        let selected = node.alternatives.first()?;
        let children = &selected.children;
        if children.is_empty() {
            // Empty reductions are leaves too. They occupy no token slot
            // and occur at the next lookahead (or EOF). A zero-width
            // terminal still has a slot and must pass the full check below.
            let index = layout.len();
            if node.token_range == (index..index) {
                let position = tokens.get(index).map_or_else(
                    || tokens.last().map_or(0, |t| t.end_byte),
                    |next| next.start_byte,
                );
                if node.byte_range != (position..position)
                    || selected.subtree.node.is_error
                    || table.is_terminal(node.symbol)
                    || !empty_rules
                        .get_or_init(|| {
                            table
                                .rules
                                .iter()
                                .filter(|rule| rule.rhs_len == 0)
                                .map(|rule| rule.lhs)
                                .collect::<HashSet<_>>()
                        })
                        .contains(&node.symbol)
                {
                    return None;
                }
                continue;
            }
            let token = tokens.get(layout.len())?;
            if node.symbol != token.symbol
                || node.byte_range != (token.start_byte..token.end_byte)
                || node.token_range != (layout.len()..layout.len() + 1)
            {
                return None;
            }
            layout.push((node.symbol, node.byte_range.clone()));
        } else {
            stack.extend(children.iter().rev().map(Arc::as_ref));
        }
    }
    (layout.len() == tokens.len()).then_some(layout)
}

fn forest_from_subtree(
    subtree: &Arc<Subtree>,
    fork_id: usize,
    tokens: &[GLRToken],
) -> Arc<ForestNode> {
    struct Open<'a> {
        subtree: &'a Arc<Subtree>,
        first_token: usize,
        children: Vec<Arc<ForestNode>>,
    }
    let open = |subtree, first_token| Open {
        subtree,
        first_token,
        children: Vec::new(),
    };

    // Adjacent terminals can share a byte boundary, and synthetic tokens can
    // have zero width. Track terminal order separately for each derivation.
    let mut cursor = 0;
    let mut current = open(subtree, cursor);
    // The ancestors of `current`. A left-recursive rule adds a level per
    // item, so long input must not use the call stack.
    let mut ancestors: Vec<Open<'_>> = Vec::new();
    loop {
        if let Some(edge) = current.subtree.children.get(current.children.len()) {
            ancestors.push(std::mem::replace(&mut current, open(&edge.subtree, cursor)));
            continue;
        }
        let Open {
            subtree,
            first_token,
            children,
        } = current;
        let byte_range = subtree.node.byte_range.clone();
        if subtree.children.is_empty()
            && tokens.get(first_token).is_some_and(|token| {
                token.symbol == subtree.node.symbol_id
                    && byte_range == (token.start_byte..token.end_byte)
            })
        {
            cursor += 1;
        }
        let node = Arc::new(ForestNode {
            symbol: subtree.node.symbol_id,
            alternatives: vec![ForkAlternative {
                fork_id,
                rule_id: None,
                children,
                subtree: Arc::clone(subtree),
            }],
            byte_range,
            token_range: first_token..cursor,
            cached_subtree: Some(Arc::clone(subtree)),
        });
        let Some(parent) = ancestors.pop() else {
            return node;
        };
        current = parent;
        current.children.push(node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chunk_identifier() {
        // Test the new ChunkIdentifier logic
        let edit = GLREdit {
            old_range: 6..7,
            new_text: b"*".to_vec(),
            old_token_range: 1..2,
            new_tokens: vec![],
            old_tokens: vec![],
            old_forest: None,
        };
        let chunk_id = ChunkIdentifier::new(None, &edit);

        // Create test tokens
        let old_tokens = vec![
            GLRToken {
                symbol: SymbolId(1),
                text: b"1".to_vec(),
                start_byte: 0,
                end_byte: 1,
            },
            GLRToken {
                symbol: SymbolId(2),
                text: b"+".to_vec(),
                start_byte: 2,
                end_byte: 3,
            },
            GLRToken {
                symbol: SymbolId(1),
                text: b"2".to_vec(),
                start_byte: 4,
                end_byte: 5,
            },
            GLRToken {
                symbol: SymbolId(2),
                text: b"-".to_vec(),
                start_byte: 6,
                end_byte: 7,
            },
            GLRToken {
                symbol: SymbolId(1),
                text: b"3".to_vec(),
                start_byte: 8,
                end_byte: 9,
            },
        ];

        let new_tokens = vec![
            GLRToken {
                symbol: SymbolId(1),
                text: b"1".to_vec(),
                start_byte: 0,
                end_byte: 1,
            },
            GLRToken {
                symbol: SymbolId(2),
                text: b"+".to_vec(),
                start_byte: 2,
                end_byte: 3,
            },
            GLRToken {
                symbol: SymbolId(1),
                text: b"2".to_vec(),
                start_byte: 4,
                end_byte: 5,
            },
            GLRToken {
                symbol: SymbolId(2),
                text: b"*".to_vec(),
                start_byte: 6,
                end_byte: 7,
            },
            GLRToken {
                symbol: SymbolId(1),
                text: b"3".to_vec(),
                start_byte: 8,
                end_byte: 9,
            },
        ];

        // Test prefix boundary detection
        let prefix_len = chunk_id.find_prefix_boundary(&old_tokens, &new_tokens);
        assert_eq!(prefix_len, 3); // First 3 tokens are unchanged and before the edit

        // Test suffix boundary detection (with proper delta)
        let edit_delta =
            (edit.new_text.len() as isize) - ((edit.old_range.end - edit.old_range.start) as isize);
        let suffix_len = chunk_id.find_suffix_boundary(&old_tokens, &new_tokens, edit_delta);
        assert_eq!(suffix_len, 1); // Last token is unchanged and after the edit
    }

    #[test]
    fn test_forest_node_overlap() {
        let node = ForestNode {
            symbol: SymbolId(1),
            alternatives: vec![],
            byte_range: 10..20,
            token_range: 2..4,
            cached_subtree: None,
        };

        // Test overlapping ranges
        assert!(node.overlaps_edit(&(5..15))); // Overlaps start
        assert!(node.overlaps_edit(&(15..25))); // Overlaps end
        assert!(node.overlaps_edit(&(12..18))); // Fully contained
        assert!(node.overlaps_edit(&(5..25))); // Fully contains

        // Test non-overlapping ranges
        assert!(!node.overlaps_edit(&(0..10))); // Before
        assert!(!node.overlaps_edit(&(20..30))); // After
    }

    #[test]
    fn test_subtree_reuse_counter() {
        reset_reuse_counter();
        assert_eq!(get_reuse_count(), 0);

        let node = ForestNode {
            symbol: SymbolId(1),
            alternatives: vec![],
            byte_range: 10..20,
            token_range: 2..4,
            cached_subtree: None,
        };

        // Find reusable subtrees (not overlapping with edit)
        // NOTE: Subtree reuse is temporarily disabled for GLR compatibility
        let _reusable = node.find_reusable_subtrees(&(30..40));
        assert_eq!(get_reuse_count(), 0); // Reuse is disabled, count stays 0

        // Find reusable subtrees (overlapping - no reuse)
        let _reusable = node.find_reusable_subtrees(&(15..25));
        assert_eq!(get_reuse_count(), 0); // Count shouldn't increase
    }

    #[test]
    fn test_fork_tracker() {
        let mut tracker = ForkTracker::new();

        // Create initial fork
        let fork0 = tracker.create_fork(None);
        assert_eq!(fork0, 0);
        assert!(tracker.active_forks.contains(&fork0));

        // Create child forks
        let fork1 = tracker.create_fork(Some(fork0));
        let fork2 = tracker.create_fork(Some(fork0));

        assert_eq!(tracker.fork_parents[&fork1], fork0);
        assert_eq!(tracker.fork_parents[&fork2], fork0);

        // Record a merge
        tracker.merge_forks(fork1, fork2, 100);
        assert!(tracker.fork_merges[&fork1].contains(&100));
        assert!(tracker.fork_merges[&fork2].contains(&100));
    }
}
