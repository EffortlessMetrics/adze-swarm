//! Incremental parsing with the deterministic pure-Rust parser. Experimental.
//!
//! A new parse takes unchanged subtrees from the previous tree and always
//! gives the same tree and errors as a parse from scratch.
//!
//! The parser finds the edit by comparing the previous source with the new
//! one. It reuses nodes when the previous tree came from the same language
//! and an unmodified [`ParseResult`] of [`IncrementalParser`]
//! or of a [`Parser`] method that accepts a previous tree. A tree from
//! another parse method, and any tree of a language with an external scanner,
//! is parsed in full. [`last_parse_status`] reports which happened.
//!
//! Do not pass a tree whose nodes you have changed. The parser cannot tell,
//! and the changes can end up in the new tree. Pass `None` instead.
//!
//! [`IncrementalParser`]: crate::pure_incremental::IncrementalParser
//! [`ParseResult`]: crate::pure_parser::ParseResult
//! [`Parser`]: crate::pure_parser::Parser
//! [`last_parse_status`]: crate::pure_incremental::IncrementalParser::last_parse_status
#![cfg_attr(feature = "strict_docs", allow(missing_docs))]

use crate::lex::native_callback::LexContext;
use crate::pure_parser::{ParseResult, ParsedNode, Parser, TSLanguage};
use std::ops::Range;

// Re-export Point so tests can keep using pure_incremental::Point
pub use crate::pure_parser::Point;

/// Edit operation for incremental parsing
#[derive(Debug, Clone)]
pub struct Edit {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
    pub start_point: Point,
    pub old_end_point: Point,
    pub new_end_point: Point,
}

/// Snapshot of a previous parse that a later parse can take nodes from.
#[derive(Debug, Clone)]
pub struct Tree {
    pub root: ParsedNode,
    pub language: &'static TSLanguage,
    source: Vec<u8>,
}

/// Candidate for reuse, identified in a previous parse.
#[derive(Debug, Clone)]
pub struct ReusableNode {
    #[allow(dead_code)]
    symbol: u16,
    #[allow(dead_code)]
    byte_range: Range<usize>,
    #[allow(dead_code)]
    is_error: bool,
}

/// Test-visible status for the most recent incremental parse attempt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IncrementalParseStatus {
    /// True when a previous tree was supplied but nothing was taken from it.
    pub full_reparse_fallback: bool,
    /// Nodes of the new tree that were taken from the previous tree instead
    /// of being parsed. Always zero after a fallback.
    pub reused_node_count: usize,
    /// Old-source byte ranges supplied to the latest `parse_with_edits` call.
    /// A plain `parse` always reports an empty list.
    pub invalidated_ranges: Vec<Range<usize>>,
}

impl Tree {
    /// Create a new tree from a parse result. `source` must be the text that
    /// produced `root`; the tree is otherwise parsed again in full. So is a
    /// tree from [`Parser::parse_string`], which records nothing to reuse.
    /// `root` must be unchanged since it was parsed.
    pub fn new(root: ParsedNode, language: &'static TSLanguage, source: &[u8]) -> Self {
        Tree {
            root,
            language,
            source: source.to_vec(),
        }
    }

    /// Get the root node of the tree
    pub fn root_node(&self) -> &ParsedNode {
        &self.root
    }

    /// The source this tree was parsed from.
    pub(crate) fn source(&self) -> &[u8] {
        &self.source
    }

    /// Announce an edit, as Tree-sitter callers do. This snapshot keeps
    /// describing its own source, and the next parse compares that source
    /// with the new one, so there is nothing to adjust.
    pub fn edit(&mut self, _edit: &Edit) {}

    /// Collect reuse candidates from this snapshot in preorder.
    pub fn get_reusable_nodes(&self) -> Vec<ReusableNode> {
        // A long list or operator chain nests one level per element. Record
        // facts about each node instead of copying its subtree, and keep
        // the traversal off the call stack.
        let mut nodes = Vec::new();
        let mut pending = vec![&self.root];
        while let Some(node) = pending.pop() {
            nodes.push(ReusableNode {
                symbol: node.symbol(),
                byte_range: node.start_byte()..node.end_byte(),
                is_error: node.is_error(),
            });
            pending.extend(node.children().iter().rev());
        }
        nodes
    }
}

/// Experimental parser that reuses a previous tree and reports how much.
pub struct IncrementalParser {
    parser: Parser,
    last_parse_status: IncrementalParseStatus,
}

impl Default for IncrementalParser {
    fn default() -> Self {
        Self::new()
    }
}

impl IncrementalParser {
    /// Create a new incremental parser
    pub fn new() -> Self {
        IncrementalParser {
            parser: Parser::new(),
            last_parse_status: IncrementalParseStatus::default(),
        }
    }

    /// Return status for the most recent parse attempt.
    pub fn last_parse_status(&self) -> &IncrementalParseStatus {
        &self.last_parse_status
    }

    /// Set the language for parsing
    pub fn set_language(&mut self, language: &'static TSLanguage) -> Result<(), String> {
        self.parser.set_language(language)
    }

    /// Set timeout for parsing
    pub fn set_timeout_micros(&mut self, timeout: u64) {
        self.parser.set_timeout_micros(timeout);
    }

    /// Share a flag that cancels a parse once it becomes `true`.
    pub fn set_cancellation_flag(
        &mut self,
        flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) {
        self.parser.set_cancellation_flag(flag);
    }

    /// Parse `source`, taking unchanged nodes from `old_tree`.
    ///
    /// The kept nodes are copied. [`parse_with_edits`](Self::parse_with_edits)
    /// takes the tree by value and moves them instead.
    pub fn parse(&mut self, source: &str, old_tree: Option<&Tree>) -> ParseResult {
        self.parse_owned(source, old_tree.cloned())
    }

    /// Parse the new source and report the supplied edits in old-source byte
    /// coordinates, even when parsing fails or no previous tree is supplied.
    ///
    /// The edits are only reported. The parser compares the two texts, so a
    /// missing or inexact edit cannot change the result.
    pub fn parse_with_edits(
        &mut self,
        source: &str,
        old_tree: Option<Tree>,
        edits: &[Edit],
    ) -> ParseResult {
        let result = self.parse_owned(source, old_tree);
        self.last_parse_status.invalidated_ranges = edits
            .iter()
            .map(|edit| edit.start_byte..edit.old_end_byte)
            .collect();
        result
    }

    fn parse_owned(&mut self, source: &str, old_tree: Option<Tree>) -> ParseResult {
        let requested = old_tree.is_some();
        let (root, old_source) =
            old_tree.map_or((None, Vec::new()), |tree| (Some(tree.root), tree.source));
        let old = root.map(|root| (root, old_source.as_slice()));
        let (result, reuse) =
            self.parser
                .parse_reusing(source.as_bytes(), LexContext::GeneratedDriver, old);
        self.last_parse_status = IncrementalParseStatus {
            full_reparse_fallback: requested && reuse.reused_nodes == 0,
            reused_node_count: reuse.reused_nodes,
            invalidated_ranges: Vec::new(),
        };
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_edit_ranges_belong_to_the_latest_parse_attempt() {
        let language = crate::pure_parser::work_budget_tests::eof_unwind_language();
        let mut parser = IncrementalParser::new();
        parser.set_language(language).unwrap();
        let root = parser.parse("aaa", None).root.unwrap();
        let tree = Tree::new(root, language, b"aaa");
        let remove_tail = Edit {
            start_byte: 1,
            old_end_byte: 3,
            new_end_byte: 1,
            start_point: Point { row: 0, column: 1 },
            old_end_point: Point { row: 0, column: 3 },
            new_end_point: Point { row: 0, column: 1 },
        };
        let edits = std::slice::from_ref(&remove_tail);

        for previous in [None, Some(&tree)] {
            let edited = parser.parse_with_edits("a", Some(tree.clone()), edits);
            assert!(edited.errors.is_empty());
            assert_eq!(edited.root.unwrap().end_byte(), 1);
            let status = parser.last_parse_status();
            assert_eq!(status.invalidated_ranges.len(), 1);
            assert_eq!(status.invalidated_ranges[0], 1..3);
            // This handwritten lexer does not say how far it looked, so no
            // token before the edit can be kept.
            assert!(status.full_reparse_fallback);
            assert_eq!(status.reused_node_count, 0);

            let fresh = parser.parse("aaa", previous);
            assert!(fresh.errors.is_empty());
            assert_eq!(fresh.root.unwrap().end_byte(), 3);
            let status = parser.last_parse_status();
            // The same source keeps the whole previous tree.
            assert!(!status.full_reparse_fallback);
            assert_eq!(status.reused_node_count > 0, previous.is_some());
            assert!(status.invalidated_ranges.is_empty(), "{status:?}");
        }

        // A failed attempt also replaces the previous attempt's status.
        let mut unset = IncrementalParser::new();
        assert!(!unset.parse_with_edits("a", None, edits).errors.is_empty());
        assert_eq!(unset.last_parse_status().invalidated_ranges[0], 1..3);
        assert!(!unset.parse("", None).errors.is_empty());
        assert_eq!(
            *unset.last_parse_status(),
            IncrementalParseStatus::default()
        );
    }

    #[test]
    fn test_edit_creation() {
        let edit = Edit {
            start_byte: 5,
            old_end_byte: 10,
            new_end_byte: 15,
            start_point: Point { row: 0, column: 5 },
            old_end_point: Point { row: 0, column: 10 },
            new_end_point: Point { row: 0, column: 15 },
        };

        assert_eq!(edit.start_byte, 5);
        assert_eq!(edit.new_end_byte - edit.old_end_byte, 5);
    }

    #[test]
    fn test_tree_edit() {
        // Create a simple tree
        let node = ParsedNode {
            symbol: 1,
            children: vec![],
            start_byte: 0,
            end_byte: 20,
            start_point: Point { row: 0, column: 0 },
            end_point: Point { row: 0, column: 20 },
            is_extra: false,
            is_error: false,
            is_missing: false,
            is_named: true,
            field_id: None,
            display_alias: None,
            language: None,
            reuse: None,
        };

        let language = {
            &crate::pure_parser::TSLanguage {
                version: 15,
                symbol_count: 10,
                alias_count: 0,
                token_count: 5,
                external_token_count: 0,
                state_count: 20,
                large_state_count: 10,
                production_id_count: 0,
                field_count: 0,
                max_alias_sequence_length: 0,
                production_id_map: std::ptr::null(),
                parse_table: std::ptr::null(),
                small_parse_table: std::ptr::null(),
                small_parse_table_map: std::ptr::null(),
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
                external_scanner: crate::pure_parser::ExternalScanner {
                    states: std::ptr::null(),
                    symbol_map: std::ptr::null(),
                    create: None,
                    destroy: None,
                    scan: None,
                    serialize: None,
                    deserialize: None,
                },
                primary_state_ids: std::ptr::null(),
                production_lhs_index: std::ptr::null(),
                production_count: 0,
                eof_symbol: 0,
                rules: std::ptr::null(),
                rule_count: 0,
            }
        };

        let mut tree = Tree::new(node, language, b"original source code");

        // Apply an edit
        let edit = Edit {
            start_byte: 8,
            old_end_byte: 14,
            new_end_byte: 20,
            start_point: Point { row: 0, column: 8 },
            old_end_point: Point { row: 0, column: 14 },
            new_end_point: Point { row: 0, column: 20 },
        };

        tree.edit(&edit);

        // The snapshot still provides reuse candidates.
        let reusable = tree.get_reusable_nodes();
        assert!(!reusable.is_empty());
    }
}
