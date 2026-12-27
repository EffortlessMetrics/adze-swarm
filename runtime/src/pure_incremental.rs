//! Incremental parsing for pure Rust implementation.
#![cfg_attr(feature = "strict_docs", allow(missing_docs))]

// Incremental parsing support for pure-Rust parser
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

/// Snapshot of a previous parse used to find reuse candidates.
#[derive(Debug, Clone)]
pub struct Tree {
    pub root: ParsedNode,
    pub language: &'static TSLanguage,
    #[allow(dead_code)]
    source: Vec<u8>,
}

/// Candidate for reuse, identified in a previous parse.
#[derive(Debug, Clone)]
pub struct ReusableNode {
    #[allow(dead_code)]
    node: ParsedNode,
    #[allow(dead_code)]
    byte_range: Range<usize>,
    #[allow(dead_code)]
    is_error: bool,
}

/// Test-visible status for the most recent incremental parse attempt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IncrementalParseStatus {
    /// True when incremental parsing fell back to a full parse.
    pub full_reparse_fallback: bool,
    /// Number of reuse candidates discovered in the previous tree.
    /// A full reparse can discover candidates without reusing them.
    pub reused_node_count: usize,
    /// Old-source byte ranges supplied to the latest `parse_with_edits` call.
    /// A plain `parse` always reports an empty list.
    pub invalidated_ranges: Vec<Range<usize>>,
}

impl Tree {
    /// Create a new tree from a parse result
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

    /// Visit the affected nodes of this snapshot. This experimental method
    /// leaves node positions unchanged. Use the new parse for current ranges.
    pub fn edit(&mut self, edit: &Edit) {
        // Traverse a copy of the original root.
        self.edit_node(&mut self.root.clone(), edit);
    }

    /// Visit nodes that might be affected by the edit.
    fn edit_node(&self, node: &mut ParsedNode, edit: &Edit) {
        // If node is entirely before the edit, no changes needed
        if node.end_byte() <= edit.start_byte {
            return;
        }

        // Calculate the shifts a node after the edit would need.
        if node.start_byte() >= edit.old_end_byte {
            let _byte_delta = (edit.new_end_byte as isize) - (edit.old_end_byte as isize);
            let _row_delta = edit.new_end_point.row as i32 - edit.old_end_point.row as i32;

            // Update positions (would need mutable access to ParsedNode fields)
            // node.start_byte += byte_delta;
            // node.end_byte += byte_delta;
            // node.start_point.row += row_delta;
            // node.end_point.row += row_delta;
        }

        // Recursively edit children
        for child in node.children() {
            self.edit_node(&mut child.clone(), edit);
        }
    }

    /// Collect reuse candidates from this snapshot.
    pub fn get_reusable_nodes(&self) -> Vec<ReusableNode> {
        let mut nodes = Vec::new();
        self.collect_reusable_nodes(&self.root, &mut nodes);
        nodes
    }

    fn collect_reusable_nodes(&self, node: &ParsedNode, nodes: &mut Vec<ReusableNode>) {
        // Add this node as reusable
        nodes.push(ReusableNode {
            node: node.clone(),
            byte_range: node.start_byte()..node.end_byte(),
            is_error: node.is_error(),
        });

        // Collect from children
        for child in node.children() {
            self.collect_reusable_nodes(child, nodes);
        }
    }
}

/// Experimental parser that reports reuse candidates and full-reparse fallback.
pub struct IncrementalParser {
    parser: Parser,
    previous_tree: Option<Tree>,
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
            previous_tree: None,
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

    /// Parse the input without edits. Supplying a previous tree currently
    /// collects reuse candidates and falls back to a full parse.
    pub fn parse(&mut self, source: &str, old_tree: Option<&Tree>) -> ParseResult {
        self.last_parse_status = IncrementalParseStatus::default();

        // Count potential reuse even though the parser currently reparses.
        if let Some(tree) = old_tree {
            self.previous_tree = Some(tree.clone());

            let reusable_nodes = tree.get_reusable_nodes();
            self.last_parse_status.reused_node_count = reusable_nodes.len();
            self.last_parse_status.full_reparse_fallback = true;

            // TODO: Implement actual incremental parsing logic
            // For now, fall back to full reparse
        }

        // Parse from scratch
        let result = self.parser.parse_string(source);

        // Store the tree for next parse
        if let Some(root) = &result.root
            && let Some(language) = self.parser.language()
        {
            self.previous_tree = Some(Tree::new(root.clone(), language, source.as_bytes()));
        }

        result
    }

    /// Parse the new source and report the supplied edits in old-source byte
    /// coordinates, even when parsing fails or no previous tree is supplied.
    pub fn parse_with_edits(
        &mut self,
        source: &str,
        mut old_tree: Option<Tree>,
        edits: &[Edit],
    ) -> ParseResult {
        // Visit the previous tree for each edit.
        if let Some(ref mut tree) = old_tree {
            for edit in edits {
                tree.edit(edit);
            }
        }

        // Record these edits after parse resets the status, even on failure.
        let result = self.parse(source, old_tree.as_ref());
        self.last_parse_status.invalidated_ranges = edits
            .iter()
            .map(|edit| edit.start_byte..edit.old_end_byte)
            .collect();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_incremental_parser_creation() {
        let parser = IncrementalParser::new();
        assert!(parser.previous_tree.is_none());
    }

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
            assert!(status.full_reparse_fallback);

            let fresh = parser.parse("aaa", previous);
            assert!(fresh.errors.is_empty());
            assert_eq!(fresh.root.unwrap().end_byte(), 3);
            let status = parser.last_parse_status();
            assert_eq!(status.full_reparse_fallback, previous.is_some());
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
