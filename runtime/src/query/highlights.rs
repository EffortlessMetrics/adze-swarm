// Syntax highlighting support using queries
use super::{Query, QueryCursor};
use crate::parser_v4::ParseNode;
use std::cmp::Reverse;
use std::collections::HashMap;

/// Standard capture names for syntax highlighting
pub mod capture_names {
    pub const COMMENT: &str = "comment";
    pub const STRING: &str = "string";
    pub const NUMBER: &str = "number";
    pub const KEYWORD: &str = "keyword";
    pub const FUNCTION: &str = "function";
    pub const FUNCTION_CALL: &str = "function.call";
    pub const METHOD: &str = "method";
    pub const METHOD_CALL: &str = "method.call";
    pub const VARIABLE: &str = "variable";
    pub const VARIABLE_BUILTIN: &str = "variable.builtin";
    pub const CONSTANT: &str = "constant";
    pub const CONSTANT_BUILTIN: &str = "constant.builtin";
    pub const TYPE: &str = "type";
    pub const TYPE_BUILTIN: &str = "type.builtin";
    pub const PROPERTY: &str = "property";
    pub const OPERATOR: &str = "operator";
    pub const PUNCTUATION_BRACKET: &str = "punctuation.bracket";
    pub const PUNCTUATION_DELIMITER: &str = "punctuation.delimiter";
    pub const PUNCTUATION_SPECIAL: &str = "punctuation.special";
    pub const ATTRIBUTE: &str = "attribute";
    pub const NAMESPACE: &str = "namespace";
    pub const MODULE: &str = "module";
    pub const LABEL: &str = "label";
    pub const TAG: &str = "tag";
    pub const ERROR: &str = "error";
}

/// A highlighted range in the source code
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Highlight {
    /// Start byte offset
    pub start_byte: usize,
    /// End byte offset
    pub end_byte: usize,
    /// Highlight name (e.g., "keyword", "string", etc.)
    pub highlight: String,
}

/// Highlighter that uses Tree-sitter queries
pub struct Highlighter {
    /// The highlight query
    query: Query,
    /// Mapping from capture indices to highlight names
    highlight_map: HashMap<u32, String>,
}

impl Highlighter {
    /// Create a new highlighter from a query
    pub fn new(query: Query) -> Self {
        let mut highlight_map = HashMap::new();

        // Map capture names to highlight names
        // By convention, captures are named after the highlight they produce
        for (name, &index) in &query.capture_names {
            highlight_map.insert(index, name.clone());
        }

        Highlighter {
            query,
            highlight_map,
        }
    }

    /// Highlight a parse tree.
    ///
    /// Returns non-overlapping ranges in source order. Where captures nest, the
    /// innermost one wins; where two cover the same range, the pattern written
    /// first wins.
    ///
    /// There is no source text here, so a pattern with a literal token or a
    /// text predicate such as `#eq?` or `#match?` matches nothing. See
    /// [`QueryCursor::matches`].
    pub fn highlight(&self, root: &ParseNode) -> Vec<Highlight> {
        let mut highlights = Vec::new();
        let mut cursor = QueryCursor::new();

        // Execute query and collect matches, in the order the patterns are written
        let mut matches = cursor.collect_matches(&self.query, root);
        matches.sort_by_key(|query_match| query_match.pattern_index);

        // Convert matches to highlights
        for query_match in matches {
            for capture in query_match.captures {
                if let Some(highlight_name) = self.highlight_map.get(&capture.index) {
                    highlights.push(Highlight {
                        start_byte: capture.node.start_byte,
                        end_byte: capture.node.end_byte,
                        highlight: highlight_name.clone(),
                    });
                }
            }
        }

        // Remove overlapping highlights (keep the more specific one)
        self.remove_overlaps(&mut highlights);

        highlights
    }

    /// Remove overlapping highlights, keeping the more specific ones
    fn remove_overlaps(&self, highlights: &mut Vec<Highlight>) {
        if highlights.is_empty() {
            return;
        }

        // Later starts and shorter ranges are more specific. Among equal ranges
        // the first match wins, so visit the others first and let it cover them.
        // The sort is stable and keeps that reversed order.
        let mut order: Vec<&Highlight> = highlights
            .iter()
            .rev()
            .filter(|range| range.start_byte < range.end_byte)
            .collect();
        order.sort_by_key(|range| (range.start_byte, Reverse(range.end_byte)));

        let mut result = Vec::new();
        // Ranges still open at `position`, with the most specific one last.
        let mut open: Vec<&Highlight> = Vec::new();
        let mut position = 0;
        for next in order.into_iter().map(Some).chain(std::iter::once(None)) {
            let limit = next.map_or(usize::MAX, |range| range.start_byte);
            while let Some(&range) = open.last() {
                let end = range.end_byte.min(limit);
                if position < end {
                    result.push(Highlight {
                        start_byte: position,
                        end_byte: end,
                        highlight: range.highlight.clone(),
                    });
                    position = end;
                }
                if range.end_byte > limit {
                    break;
                }
                open.pop();
            }
            if let Some(next) = next {
                position = limit;
                open.push(next);
            }
        }

        *highlights = result;
    }
}

/// Theme colors for syntax highlighting
#[derive(Debug, Clone)]
pub struct Theme {
    /// Colors for different highlight types
    pub colors: HashMap<String, Color>,
    /// Default color for unhighlighted text
    pub default_color: Color,
    /// Background color
    pub background_color: Color,
}

/// Color representation
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub fn new(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b }
    }

    /// Convert to hex string
    pub fn to_hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

impl Theme {
    /// Create a default dark theme
    pub fn dark() -> Self {
        let mut colors = HashMap::new();

        // Dark theme colors
        colors.insert(capture_names::COMMENT.to_string(), Color::new(106, 153, 85));
        colors.insert(capture_names::STRING.to_string(), Color::new(206, 145, 120));
        colors.insert(capture_names::NUMBER.to_string(), Color::new(181, 206, 168));
        colors.insert(
            capture_names::KEYWORD.to_string(),
            Color::new(197, 134, 192),
        );
        colors.insert(
            capture_names::FUNCTION.to_string(),
            Color::new(220, 220, 170),
        );
        colors.insert(
            capture_names::VARIABLE.to_string(),
            Color::new(156, 220, 254),
        );
        colors.insert(
            capture_names::CONSTANT.to_string(),
            Color::new(79, 193, 255),
        );
        colors.insert(capture_names::TYPE.to_string(), Color::new(78, 201, 176));
        colors.insert(
            capture_names::OPERATOR.to_string(),
            Color::new(212, 212, 212),
        );
        colors.insert(
            capture_names::PUNCTUATION_BRACKET.to_string(),
            Color::new(212, 212, 212),
        );
        colors.insert(capture_names::ERROR.to_string(), Color::new(244, 71, 71));

        Theme {
            colors,
            default_color: Color::new(212, 212, 212),
            background_color: Color::new(30, 30, 30),
        }
    }

    /// Create a default light theme
    pub fn light() -> Self {
        let mut colors = HashMap::new();

        // Light theme colors
        colors.insert(capture_names::COMMENT.to_string(), Color::new(0, 128, 0));
        colors.insert(capture_names::STRING.to_string(), Color::new(163, 21, 21));
        colors.insert(capture_names::NUMBER.to_string(), Color::new(9, 134, 88));
        colors.insert(capture_names::KEYWORD.to_string(), Color::new(0, 0, 255));
        colors.insert(capture_names::FUNCTION.to_string(), Color::new(121, 94, 38));
        colors.insert(capture_names::VARIABLE.to_string(), Color::new(0, 16, 128));
        colors.insert(
            capture_names::CONSTANT.to_string(),
            Color::new(38, 127, 153),
        );
        colors.insert(capture_names::TYPE.to_string(), Color::new(38, 127, 153));
        colors.insert(capture_names::OPERATOR.to_string(), Color::new(0, 0, 0));
        colors.insert(
            capture_names::PUNCTUATION_BRACKET.to_string(),
            Color::new(0, 0, 0),
        );
        colors.insert(capture_names::ERROR.to_string(), Color::new(255, 0, 0));

        Theme {
            colors,
            default_color: Color::new(0, 0, 0),
            background_color: Color::new(255, 255, 255),
        }
    }

    /// Get color for a highlight type
    pub fn get_color(&self, highlight: &str) -> Color {
        self.colors
            .get(highlight)
            .copied()
            .unwrap_or(self.default_color)
    }
}

/// Example highlight queries for common languages
pub mod queries {
    pub const RUST_HIGHLIGHTS: &str = r#"
; Comments
(line_comment) @comment
(block_comment) @comment

; Strings
(string_literal) @string
(char_literal) @string

; Numbers
(integer_literal) @number
(float_literal) @number

; Keywords
[
  "as" "async" "await" "break" "const" "continue" "crate" "dyn"
  "else" "enum" "extern" "false" "fn" "for" "if" "impl" "in"
  "let" "loop" "match" "mod" "move" "mut" "pub" "ref" "return"
  "self" "Self" "static" "struct" "super" "trait" "true" "type"
  "unsafe" "use" "where" "while"
] @keyword

; Functions
(function_item name: (identifier) @function)
(call_expression function: (identifier) @function.call)

; Types
(type_identifier) @type
(primitive_type) @type.builtin

; Variables
(identifier) @variable

; Operators
[
  "+" "-" "*" "/" "%" "^" "!" "&" "|" "&&" "||"
  "<<" ">>" "==" "!=" "<" "<=" ">" ">="
  "=" "+=" "-=" "*=" "/=" "%=" "^=" "&=" "|="
  "<<=" ">>=" "?" "=>" "->" "::" ".." "..="
] @operator

; Punctuation
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
["." "," ":" ";"] @punctuation.delimiter
"#;

    pub const PYTHON_HIGHLIGHTS: &str = r#"
; Comments
(comment) @comment

; Strings
(string) @string

; Numbers
(integer) @number
(float) @number

; Keywords
[
  "and" "as" "assert" "async" "await" "break" "class" "continue"
  "def" "del" "elif" "else" "except" "finally" "for" "from"
  "global" "if" "import" "in" "is" "lambda" "nonlocal" "not"
  "or" "pass" "raise" "return" "try" "while" "with" "yield"
] @keyword

; Functions
(function_definition name: (identifier) @function)
(call function: (identifier) @function.call)

; Constants
(true) @constant.builtin
(false) @constant.builtin
(none) @constant.builtin

; Variables
(identifier) @variable
"#;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::ast::{Pattern, PatternNode, Query};
    use adze_ir::SymbolId;

    fn leaf(symbol: u16, start: usize, end: usize) -> ParseNode {
        ParseNode {
            symbol: SymbolId(symbol),
            symbol_id: SymbolId(symbol),
            start_byte: start,
            end_byte: end,
            field_name: None,
            alias_symbol_id: None,
            children: vec![],
        }
    }

    fn pattern_with_capture(symbol: u16, capture: u32) -> Pattern {
        let root = PatternNode::new(SymbolId(symbol), true).with_capture(capture);
        Pattern {
            root,
            predicates: Vec::new(),
            start_byte: 0,
        }
    }

    fn query_with_named_captures(captures: &[(&str, u32)], patterns: Vec<Pattern>) -> Query {
        let mut q = Query::new();
        for (name, idx) in captures {
            q.capture_names.insert((*name).to_string(), *idx);
        }
        q.patterns = patterns;
        q
    }

    #[test]
    fn capture_names_constants_are_distinct() {
        assert_eq!(capture_names::COMMENT, "comment");
        assert_eq!(capture_names::KEYWORD, "keyword");
        assert_ne!(capture_names::FUNCTION, capture_names::FUNCTION_CALL);
        assert_ne!(capture_names::METHOD, capture_names::METHOD_CALL);
    }

    #[test]
    fn color_new_stores_components() {
        let c = Color::new(10, 20, 30);
        assert_eq!(c.r, 10);
        assert_eq!(c.g, 20);
        assert_eq!(c.b, 30);
    }

    #[test]
    fn color_to_hex_zero_pads_each_channel() {
        assert_eq!(Color::new(0, 0, 0).to_hex(), "#000000");
        assert_eq!(Color::new(255, 255, 255).to_hex(), "#ffffff");
        assert_eq!(Color::new(1, 2, 3).to_hex(), "#010203");
        assert_eq!(Color::new(171, 205, 239).to_hex(), "#abcdef");
    }

    #[test]
    fn color_equality_compares_components() {
        assert_eq!(Color::new(1, 2, 3), Color::new(1, 2, 3));
        assert_ne!(Color::new(1, 2, 3), Color::new(3, 2, 1));
    }

    #[test]
    fn theme_dark_has_distinct_default_and_background() {
        let theme = Theme::dark();
        assert_ne!(theme.default_color, theme.background_color);
        assert_eq!(theme.background_color, Color::new(30, 30, 30));
    }

    #[test]
    fn theme_light_has_distinct_default_and_background() {
        let theme = Theme::light();
        assert_eq!(theme.background_color, Color::new(255, 255, 255));
        assert_eq!(theme.default_color, Color::new(0, 0, 0));
    }

    #[test]
    fn theme_get_color_returns_default_for_unknown_highlight() {
        let theme = Theme::dark();
        let unknown = theme.get_color("not.a.real.highlight");
        assert_eq!(unknown, theme.default_color);
    }

    #[test]
    fn theme_get_color_returns_specific_for_known_highlight() {
        let theme = Theme::dark();
        let keyword_color = theme.get_color(capture_names::KEYWORD);
        assert_eq!(keyword_color, Color::new(197, 134, 192));
    }

    #[test]
    fn highlighter_with_empty_query_returns_no_highlights() {
        let highlighter = Highlighter::new(Query::new());
        let root = leaf(1, 0, 5);
        assert!(highlighter.highlight(&root).is_empty());
    }

    #[test]
    fn highlighter_returns_highlight_for_matched_capture() {
        let query = query_with_named_captures(&[("keyword", 0)], vec![pattern_with_capture(42, 0)]);
        let highlighter = Highlighter::new(query);
        let root = leaf(42, 3, 7);
        let highlights = highlighter.highlight(&root);
        assert_eq!(highlights.len(), 1);
        assert_eq!(highlights[0].start_byte, 3);
        assert_eq!(highlights[0].end_byte, 7);
        assert_eq!(highlights[0].highlight, "keyword");
    }

    #[test]
    fn highlight_struct_equality_compares_all_fields() {
        let a = Highlight {
            start_byte: 0,
            end_byte: 4,
            highlight: "keyword".to_string(),
        };
        let b = Highlight {
            start_byte: 0,
            end_byte: 4,
            highlight: "keyword".to_string(),
        };
        let c = Highlight {
            start_byte: 0,
            end_byte: 5,
            highlight: "keyword".to_string(),
        };
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn highlight_query_example_constants_are_non_empty() {
        assert!(queries::RUST_HIGHLIGHTS.contains("@keyword"));
        assert!(queries::PYTHON_HIGHLIGHTS.contains("@keyword"));
        assert!(queries::RUST_HIGHLIGHTS.contains("@comment"));
    }

    #[test]
    fn remove_overlaps_keeps_disjoint_highlights_in_order() {
        let highlighter = Highlighter::new(Query::new());
        let mut highlights = vec![
            Highlight {
                start_byte: 0,
                end_byte: 3,
                highlight: "a".into(),
            },
            Highlight {
                start_byte: 5,
                end_byte: 8,
                highlight: "b".into(),
            },
        ];
        highlighter.remove_overlaps(&mut highlights);
        assert_eq!(highlights.len(), 2);
        assert_eq!(highlights[0].highlight, "a");
        assert_eq!(highlights[1].highlight, "b");
    }

    #[test]
    fn remove_overlaps_keeps_specific_inner_highlight() {
        let highlighter = Highlighter::new(Query::new());
        // Outer 0..10, inner 3..6 (fully contained).
        let mut highlights = vec![
            Highlight {
                start_byte: 0,
                end_byte: 10,
                highlight: "outer".into(),
            },
            Highlight {
                start_byte: 3,
                end_byte: 6,
                highlight: "inner".into(),
            },
        ];
        highlighter.remove_overlaps(&mut highlights);
        // The inner highlight must survive.
        assert!(highlights.iter().any(|h| h.highlight == "inner"));
    }

    #[test]
    fn remove_overlaps_on_empty_input_is_noop() {
        let highlighter = Highlighter::new(Query::new());
        let mut highlights: Vec<Highlight> = vec![];
        highlighter.remove_overlaps(&mut highlights);
        assert!(highlights.is_empty());
    }

    fn flatten(ranges: &[(usize, usize, &str)]) -> Vec<(usize, usize, String)> {
        let mut highlights = ranges
            .iter()
            .map(|&(start_byte, end_byte, name)| Highlight {
                start_byte,
                end_byte,
                highlight: name.into(),
            })
            .collect();
        Highlighter::new(Query::new()).remove_overlaps(&mut highlights);
        highlights
            .into_iter()
            .map(|h| (h.start_byte, h.end_byte, h.highlight))
            .collect()
    }

    fn expect(ranges: &[(usize, usize, &str)]) -> Vec<(usize, usize, String)> {
        ranges.iter().map(|&(s, e, n)| (s, e, n.into())).collect()
    }

    #[test]
    fn remove_overlaps_does_not_spread_a_later_highlight() {
        // The gap 14..16 has no highlight, and "last" appears once.
        assert_eq!(
            flatten(&[
                (0, 10, "outer"),
                (2, 10, "inner"),
                (12, 14, "mid"),
                (16, 20, "last")
            ]),
            expect(&[
                (0, 2, "outer"),
                (2, 10, "inner"),
                (12, 14, "mid"),
                (16, 20, "last")
            ])
        );
    }

    #[test]
    fn remove_overlaps_keeps_inner_highlight_that_starts_with_outer() {
        assert_eq!(
            flatten(&[(0, 3, "inner"), (0, 10, "outer")]),
            expect(&[(0, 3, "inner"), (3, 10, "outer")])
        );
    }

    #[test]
    fn remove_overlaps_resumes_each_enclosing_highlight() {
        assert_eq!(
            flatten(&[(0, 12, "a"), (2, 8, "b"), (4, 6, "c")]),
            expect(&[
                (0, 2, "a"),
                (2, 4, "b"),
                (4, 6, "c"),
                (6, 8, "b"),
                (8, 12, "a")
            ])
        );
    }

    #[test]
    fn remove_overlaps_drops_empty_ranges_and_splits_partial_overlaps() {
        assert_eq!(
            flatten(&[(0, 6, "a"), (3, 3, "empty"), (4, 9, "b")]),
            expect(&[(0, 4, "a"), (4, 9, "b")])
        );
    }

    #[test]
    fn highlighter_prefers_the_first_pattern_for_one_range() {
        let query = query_with_named_captures(
            &[("function", 0), ("variable", 1)],
            vec![pattern_with_capture(42, 0), pattern_with_capture(42, 1)],
        );
        let highlights = Highlighter::new(query).highlight(&leaf(42, 3, 7));
        assert_eq!(highlights.len(), 1);
        assert_eq!(highlights[0].highlight, "function");
    }
}
