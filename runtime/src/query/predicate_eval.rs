// Predicate evaluation for query patterns
use super::ast::Predicate;
use crate::parser_v4::ParseNode;
use regex::Regex;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The compiled regexes of a query by their text, for use in many runs.
pub(super) type SharedRegexes = Arc<HashMap<String, Regex>>;

/// Compile the regexes of a query once.
#[cfg(feature = "query")]
pub(super) fn compile_regexes(query: &super::ast::Query) -> SharedRegexes {
    let predicates = query.patterns.iter().flat_map(|it| &it.predicates);
    let texts = predicates.filter_map(|predicate| match predicate {
        Predicate::Match { regex, .. } | Predicate::NotMatch { regex, .. } => Some(regex),
        _ => None,
    });
    // The matcher treats a regex that does not compile as unavailable.
    let compiled = texts.filter_map(|text| Some((text.clone(), Regex::new(text).ok()?)));
    Arc::new(compiled.collect())
}

/// Context for predicate evaluation
pub struct PredicateContext<'a> {
    /// Source text
    pub source: &'a str,
    /// Regex cache
    regex_cache: RefCell<HashMap<String, Regex>>,
    /// Regexes that were compiled before.
    shared: SharedRegexes,
}

impl<'a> PredicateContext<'a> {
    /// Create a new predicate context
    pub fn new(source: &'a str) -> Self {
        PredicateContext {
            source,
            regex_cache: RefCell::new(HashMap::new()),
            shared: SharedRegexes::default(),
        }
    }

    /// Predicate-only context for pre-resolved occurrence texts.
    ///
    /// The shared engine resolves capture texts itself (recursive nodes or
    /// flat records); only the regex cache needs context state.
    pub fn for_resolved_texts() -> PredicateContext<'static> {
        Self::with_regexes(SharedRegexes::default())
    }

    /// A context for resolved texts that already has these regexes.
    pub(super) fn with_regexes(shared: SharedRegexes) -> PredicateContext<'static> {
        PredicateContext {
            source: "",
            regex_cache: RefCell::new(HashMap::new()),
            shared,
        }
    }

    /// Get text for a node
    pub fn node_text(&self, node: &ParseNode) -> Option<&str> {
        self.source.get(node.start_byte..node.end_byte)
    }

    /// Evaluate a predicate against pre-resolved occurrence texts.
    ///
    /// `None` entries mark unavailable text and fail the constraint closed,
    /// as does an empty slot. Otherwise universal semantics apply: every
    /// occurrence must satisfy the constraint.
    pub fn evaluate_texts(
        &self,
        predicate: &Predicate,
        texts: &HashMap<u32, Vec<Option<&str>>>,
    ) -> bool {
        match predicate {
            Predicate::Eq {
                capture1,
                capture2,
                value,
            } => self
                .evaluate_eq_texts(*capture1, capture2.as_ref(), value.as_ref(), texts)
                .unwrap_or(false),

            Predicate::NotEq {
                capture1,
                capture2,
                value,
            } => self
                .evaluate_not_eq_texts(*capture1, capture2.as_ref(), value.as_ref(), texts)
                .unwrap_or(false),

            Predicate::Match { capture, regex } => self
                .evaluate_match_texts(*capture, regex, true, texts)
                .unwrap_or(false),

            Predicate::NotMatch { capture, regex } => self
                .evaluate_match_texts(*capture, regex, false, texts)
                .unwrap_or(false),

            Predicate::AnyOf { capture, values } => self
                .evaluate_any_of_texts(*capture, values, texts)
                .unwrap_or(false),

            Predicate::Set { .. } | Predicate::Is { .. } | Predicate::IsNot { .. } => {
                // Property predicates are handled separately
                true
            }

            Predicate::Custom { name: _, args: _ } => {
                // Custom predicates need external handlers
                // eprintln!("Warning: Custom predicate '{}' not implemented", name);
                true
            }
        }
    }

    /// All available occurrence texts for a capture slot, or `None` when
    /// the slot is empty or any occurrence text is unavailable.
    fn available_texts<'t>(texts: &[Option<&'t str>]) -> Option<Vec<&'t str>> {
        if texts.is_empty() {
            return None;
        }
        texts.iter().copied().collect()
    }

    /// Evaluate an equality comparison over resolved texts.
    fn evaluate_eq_texts(
        &self,
        capture1: u32,
        capture2: Option<&u32>,
        value: Option<&String>,
        texts: &HashMap<u32, Vec<Option<&str>>>,
    ) -> Option<bool> {
        let first = Self::available_texts(texts.get(&capture1)?)?;
        if let Some(capture2) = capture2 {
            let second = Self::available_texts(texts.get(capture2)?)?;
            let mut all = first;
            all.extend(second);
            Some(all.windows(2).all(|pair| pair[0] == pair[1]))
        } else {
            let value = value?;
            Some(first.iter().all(|text| *text == value))
        }
    }

    /// Evaluate #not-eq? over resolved texts: every occurrence must differ
    /// from the value, or from every occurrence of the second capture.
    fn evaluate_not_eq_texts(
        &self,
        capture1: u32,
        capture2: Option<&u32>,
        value: Option<&String>,
        texts: &HashMap<u32, Vec<Option<&str>>>,
    ) -> Option<bool> {
        let first = Self::available_texts(texts.get(&capture1)?)?;
        if let Some(capture2) = capture2 {
            let second = Self::available_texts(texts.get(capture2)?)?;
            let second: HashSet<_> = second.into_iter().collect();
            Some(first.iter().all(|text| !second.contains(text)))
        } else {
            let value = value?;
            Some(first.iter().all(|text| *text != value))
        }
    }

    /// Evaluate #match? (`expected` is true) or #not-match? over resolved
    /// texts: every occurrence must give the expected answer. The regex can
    /// match anywhere in a text, as in Tree-sitter.
    fn evaluate_match_texts(
        &self,
        capture: u32,
        regex_str: &str,
        expected: bool,
        texts: &HashMap<u32, Vec<Option<&str>>>,
    ) -> Option<bool> {
        let resolved = Self::available_texts(texts.get(&capture)?)?;
        let holds = |regex: &Regex| resolved.iter().all(|text| regex.is_match(text) == expected);
        if let Some(regex) = self.shared.get(regex_str) {
            return Some(holds(regex));
        }
        let mut cache = self.regex_cache.borrow_mut();
        if !cache.contains_key(regex_str) {
            // Manually constructed patterns bypass compile-time validation;
            // an invalid pattern is unavailable (`None`), never a match.
            let regex = Regex::new(regex_str).ok()?;
            cache.insert(regex_str.to_string(), regex);
        }
        cache.get(regex_str).map(holds)
    }

    /// Evaluate #any-of? over resolved texts: every occurrence must name a
    /// listed value.
    fn evaluate_any_of_texts(
        &self,
        capture: u32,
        values: &[String],
        texts: &HashMap<u32, Vec<Option<&str>>>,
    ) -> Option<bool> {
        let resolved = Self::available_texts(texts.get(&capture)?)?;
        Some(
            resolved
                .iter()
                .all(|text| values.iter().any(|value| value == text)),
        )
    }

    /// Resolve recursive-capture occurrences to optional texts, then
    /// evaluate through the shared resolved-text entry point.
    fn resolved_texts(
        &self,
        captures: &HashMap<u32, Vec<ParseNode>>,
    ) -> HashMap<u32, Vec<Option<&str>>> {
        captures
            .iter()
            .map(|(id, nodes)| (*id, nodes.iter().map(|node| self.node_text(node)).collect()))
            .collect()
    }

    /// Evaluate a predicate. Invalid or unavailable operands fail closed:
    /// they are distinct from a valid `false` comparison, and negation
    /// (`NotEq`/`NotMatch`) never turns them into `true`.
    ///
    /// Multi-occurrence captures evaluate universally: every occurrence
    /// must satisfy the constraint.
    pub fn evaluate(&self, predicate: &Predicate, captures: &HashMap<u32, Vec<ParseNode>>) -> bool {
        let texts = self.resolved_texts(captures);
        self.evaluate_texts(predicate, &texts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::SymbolId;

    fn make_node(start: usize, end: usize) -> ParseNode {
        let symbol_id = SymbolId(0);
        ParseNode {
            symbol: symbol_id,
            symbol_id,
            children: vec![],
            start_byte: start,
            end_byte: end,
            field_name: None,
            alias_symbol_id: None,
        }
    }

    #[test]
    fn test_eq_captures() {
        let source = "hello world hello";
        let ctx = PredicateContext::new(source);

        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 5)]); // "hello"
        captures.insert(1, vec![make_node(12, 17)]); // "hello"
        captures.insert(2, vec![make_node(6, 11)]); // "world"

        // Test equal captures
        let pred = Predicate::Eq {
            capture1: 0,
            capture2: Some(1),
            value: None,
        };
        assert!(ctx.evaluate(&pred, &captures));

        // Test unequal captures
        let pred = Predicate::Eq {
            capture1: 0,
            capture2: Some(2),
            value: None,
        };
        assert!(!ctx.evaluate(&pred, &captures));
    }

    #[test]
    fn test_eq_value() {
        let source = "hello world";
        let ctx = PredicateContext::new(source);

        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 5)]); // "hello"

        // Test equal to value
        let pred = Predicate::Eq {
            capture1: 0,
            capture2: None,
            value: Some("hello".to_string()),
        };
        assert!(ctx.evaluate(&pred, &captures));

        // Test not equal to value
        let pred = Predicate::Eq {
            capture1: 0,
            capture2: None,
            value: Some("world".to_string()),
        };
        assert!(!ctx.evaluate(&pred, &captures));
    }

    #[test]
    fn test_not_eq_literal_and_capture() {
        let source = "hello world";
        let ctx = PredicateContext::new(source);

        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 5)]); // "hello"
        captures.insert(1, vec![make_node(6, 11)]); // "world"

        let pred = Predicate::NotEq {
            capture1: 0,
            capture2: None,
            value: Some("world".to_string()),
        };
        assert!(ctx.evaluate(&pred, &captures));

        let pred = Predicate::NotEq {
            capture1: 0,
            capture2: Some(1),
            value: None,
        };
        assert!(ctx.evaluate(&pred, &captures));

        let pred = Predicate::NotEq {
            capture1: 0,
            capture2: None,
            value: Some("hello".to_string()),
        };
        assert!(!ctx.evaluate(&pred, &captures));
    }

    #[test]
    fn test_match_regex() {
        let source = "variable_123";
        let ctx = PredicateContext::new(source);

        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 12)]); // "variable_123"

        // Test matching regex
        let pred = Predicate::Match {
            capture: 0,
            regex: r"^[a-z_]\w*$".to_string(),
        };
        assert!(ctx.evaluate(&pred, &captures));

        // Test non-matching regex
        let pred = Predicate::Match {
            capture: 0,
            regex: r"^\d+$".to_string(),
        };
        assert!(!ctx.evaluate(&pred, &captures));
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "same regex code as test_match_regex, which takes minutes under Miri"
    )]
    fn test_not_match_regex() {
        let source = "variable_123";
        let ctx = PredicateContext::new(source);

        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 12)]); // "variable_123"

        let pred = Predicate::NotMatch {
            capture: 0,
            regex: r"^\d+$".to_string(),
        };
        assert!(ctx.evaluate(&pred, &captures));

        let pred = Predicate::NotMatch {
            capture: 0,
            regex: r"^[a-z_]\w*$".to_string(),
        };
        assert!(!ctx.evaluate(&pred, &captures));
    }

    #[test]
    fn test_any_of() {
        let source = "public";
        let ctx = PredicateContext::new(source);

        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 6)]); // "public"

        // Test matching any-of
        let pred = Predicate::AnyOf {
            capture: 0,
            values: vec![
                "public".to_string(),
                "private".to_string(),
                "protected".to_string(),
            ],
        };
        assert!(ctx.evaluate(&pred, &captures));

        // Test non-matching any-of
        let pred = Predicate::AnyOf {
            capture: 0,
            values: vec!["const".to_string(), "let".to_string(), "var".to_string()],
        };
        assert!(!ctx.evaluate(&pred, &captures));
    }

    #[test]
    fn test_predicates_fail_closed_for_missing_capture() {
        let ctx = PredicateContext::new("hello");
        let captures = HashMap::new();

        let predicates = [
            Predicate::Eq {
                capture1: 0,
                capture2: None,
                value: Some("hello".to_string()),
            },
            Predicate::NotEq {
                capture1: 0,
                capture2: None,
                value: Some("hello".to_string()),
            },
            Predicate::Match {
                capture: 0,
                regex: "hello".to_string(),
            },
            Predicate::NotMatch {
                capture: 0,
                regex: "hello".to_string(),
            },
            Predicate::AnyOf {
                capture: 0,
                values: vec!["hello".to_string()],
            },
        ];

        for predicate in predicates {
            assert!(!ctx.evaluate(&predicate, &captures));
        }
    }

    #[test]
    fn test_invalid_regex_fails_closed() {
        let ctx = PredicateContext::new("hello");
        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 5)]);

        let pred = Predicate::Match {
            capture: 0,
            regex: "(".to_string(),
        };
        assert!(!ctx.evaluate(&pred, &captures));

        let pred = Predicate::NotMatch {
            capture: 0,
            regex: "(".to_string(),
        };
        assert!(!ctx.evaluate(&pred, &captures));
    }

    #[test]
    fn test_not_eq_invalid_ranges_fail_closed() {
        // (source, start, end): out-of-bounds, reversed, non-UTF-8 boundary.
        for (source, start, end) in [("a", 0, 2), ("ab", 2, 1), ("λ", 0, 1)] {
            let ctx = PredicateContext::new(source);
            let mut captures = HashMap::new();
            captures.insert(0, vec![make_node(start, end)]);
            for predicate in [
                Predicate::Eq {
                    capture1: 0,
                    capture2: None,
                    value: Some("different".to_string()),
                },
                Predicate::NotEq {
                    capture1: 0,
                    capture2: None,
                    value: Some("different".to_string()),
                },
                Predicate::Match {
                    capture: 0,
                    regex: ".*".to_string(),
                },
                Predicate::NotMatch {
                    capture: 0,
                    regex: "different".to_string(),
                },
                Predicate::AnyOf {
                    capture: 0,
                    values: vec!["different".to_string()],
                },
            ] {
                assert!(
                    !ctx.evaluate(&predicate, &captures),
                    "{predicate:?} must fail closed for range {start}..{end} in {source:?}"
                );
            }
        }
    }

    #[test]
    fn test_capture_to_capture_invalid_operand_fails_closed() {
        let ctx = PredicateContext::new("ab");
        // Second operand out of bounds.
        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 1)]);
        captures.insert(1, vec![make_node(0, 3)]);
        for predicate in [
            Predicate::Eq {
                capture1: 0,
                capture2: Some(1),
                value: None,
            },
            Predicate::NotEq {
                capture1: 0,
                capture2: Some(1),
                value: None,
            },
        ] {
            assert!(!ctx.evaluate(&predicate, &captures));
        }
        // First operand missing, second valid.
        let mut captures = HashMap::new();
        captures.insert(1, vec![make_node(0, 1)]);
        for predicate in [
            Predicate::Eq {
                capture1: 0,
                capture2: Some(1),
                value: None,
            },
            Predicate::NotEq {
                capture1: 0,
                capture2: Some(1),
                value: None,
            },
        ] {
            assert!(!ctx.evaluate(&predicate, &captures));
        }
        // Eq with no second operand at all is unavailable, not true for NotEq.
        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 1)]);
        assert!(!ctx.evaluate(
            &Predicate::NotEq {
                capture1: 0,
                capture2: None,
                value: None,
            },
            &captures
        ));
    }

    #[test]
    fn test_eq_and_not_eq_are_inverses_on_valid_strings() {
        let ctx = PredicateContext::new("aa ab");
        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 1)]); // "a"
        captures.insert(1, vec![make_node(1, 2)]); // "a" (equal text, other range)
        captures.insert(2, vec![make_node(3, 5)]); // "ab"
        for (capture2, expected_eq) in [(1, true), (2, false)] {
            let eq = Predicate::Eq {
                capture1: 0,
                capture2: Some(capture2),
                value: None,
            };
            let not_eq = Predicate::NotEq {
                capture1: 0,
                capture2: Some(capture2),
                value: None,
            };
            assert_eq!(ctx.evaluate(&eq, &captures), expected_eq);
            assert_eq!(ctx.evaluate(&not_eq, &captures), !expected_eq);
        }
    }

    #[test]
    #[cfg_attr(
        miri,
        ignore = "each regex takes minutes to compile under Miri, and query code has no unsafe"
    )]
    fn match_searches_the_captured_text() {
        // (text, pattern, expected Match result); NotMatch must be its inverse.
        let cases: &[(&str, &str, bool)] = &[
            ("ab", "a|ab", true),
            ("a", "a|ab", true),
            ("b", "a|ab", false),
            ("ab", ".*?", true),
            ("", ".*?", true),
            ("ab", ".+?", true),
            ("abc", "^[a-z]+$", true),
            ("abc1", "^[a-z]+$", false),
            // Alternatives and comments need no wrapping.
            ("xab", "^a|b$", true),
            ("fox", "(?x)^fo # exact (word", true),
            ("abc", "[a-z]+", true),
            ("abc1", "[a-z]+", true),
            ("abc1", "^[a-z]", true),
            ("1abc", "^[a-z]", false),
            ("abc1", "[a-z]$", false),
            ("", "a*", true),
            ("", "a+", false),
            ("", "", true),
            ("a", "", true),
            ("abc", "(?m)^[a-z]+$", true),
            ("a\nb", "(?s).*", true),
            ("a\nb", "(?m)^b$", true),
            ("a\nb", "^b$", false),
            ("abc\ndef", "(?m)(?:^[a-z]+$\\n?)+", true),
            ("λλ", "λ+", true),
            ("λλa", "λ+", true),
            ("αβγ", r"\p{Greek}+", true),
            ("λ", ".", true),
            ("λλ", "^.$", false),
        ];
        for (text, pattern, expected) in cases {
            let ctx = PredicateContext::new(text);
            let mut captures = HashMap::new();
            captures.insert(0, vec![make_node(0, text.len())]);
            let matched = Predicate::Match {
                capture: 0,
                regex: pattern.to_string(),
            };
            let not_matched = Predicate::NotMatch {
                capture: 0,
                regex: pattern.to_string(),
            };
            assert_eq!(
                ctx.evaluate(&matched, &captures),
                *expected,
                "#match? {pattern:?} on {text:?}"
            );
            assert_eq!(
                ctx.evaluate(&not_matched, &captures),
                !expected,
                "#not-match? {pattern:?} on {text:?}"
            );
        }
    }

    #[test]
    fn test_invalid_node_range_fails_closed() {
        let ctx = PredicateContext::new("hello");
        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 50)]);

        let predicates = [
            Predicate::Eq {
                capture1: 0,
                capture2: None,
                value: Some("hello".to_string()),
            },
            Predicate::Match {
                capture: 0,
                regex: "hello".to_string(),
            },
            Predicate::NotMatch {
                capture: 0,
                regex: "world".to_string(),
            },
            Predicate::AnyOf {
                capture: 0,
                values: vec!["hello".to_string()],
            },
        ];

        for predicate in predicates {
            assert!(!ctx.evaluate(&predicate, &captures));
        }
    }

    #[test]
    fn test_malformed_match_pattern_fails_closed_on_both_surfaces() {
        let source = "a";
        let ctx = PredicateContext::new(source);
        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 1)]);

        // Manually constructed predicate: an invalid pattern is unavailable,
        // never a match, and negation never turns it into a match.
        let matched = Predicate::Match {
            capture: 0,
            regex: "a)|(b".to_string(),
        };
        assert!(!ctx.evaluate(&matched, &captures));
        let not_matched = Predicate::NotMatch {
            capture: 0,
            regex: "a)|(b".to_string(),
        };
        assert!(!ctx.evaluate(&not_matched, &captures));
    }

    #[test]
    fn test_repeated_captures_evaluate_universally() {
        // "ab ab": occurrences at [0..2] and [3..5].
        let source = "ab ab";
        let ctx = PredicateContext::new(source);
        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 2), make_node(3, 5)]);

        // Both occurrences satisfy the pattern.
        let matched = Predicate::Match {
            capture: 0,
            regex: "ab".to_string(),
        };
        assert!(ctx.evaluate(&matched, &captures));
        let not_matched = Predicate::NotMatch {
            capture: 0,
            regex: "ab".to_string(),
        };
        assert!(!ctx.evaluate(&not_matched, &captures));

        // Equality across occurrences: both are "ab".
        let eq = Predicate::Eq {
            capture1: 0,
            capture2: None,
            value: Some("ab".to_string()),
        };
        assert!(ctx.evaluate(&eq, &captures));
    }

    #[test]
    fn test_failing_nonfinal_occurrence_is_not_hidden() {
        // "ab cd": first occurrence matches, second does not. The failing
        // nonfinal... (here final) occurrence must fail the predicate even
        // though an earlier occurrence passes.
        let source = "ab cd";
        let ctx = PredicateContext::new(source);
        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 2), make_node(3, 5)]);

        let matched = Predicate::Match {
            capture: 0,
            regex: "ab".to_string(),
        };
        assert!(
            !ctx.evaluate(&matched, &captures),
            "a failing occurrence must fail the predicate even when another passes"
        );
        // The negated predicate is universal too, as in Tree-sitter: "ab"
        // matches, so not every occurrence is free of a match.
        let not_matched = |regex: &str| Predicate::NotMatch {
            capture: 0,
            regex: regex.to_string(),
        };
        assert!(!ctx.evaluate(&not_matched("ab"), &captures));
        assert!(!ctx.evaluate(&not_matched("cd"), &captures));
        assert!(ctx.evaluate(&not_matched("ef"), &captures));

        // And the reverse: failing FIRST occurrence is not hidden by a
        // passing final occurrence.
        let mut reversed = HashMap::new();
        reversed.insert(0, vec![make_node(3, 5), make_node(0, 2)]);
        assert!(!ctx.evaluate(&matched, &reversed));
    }

    #[test]
    fn test_inequality_holds_for_every_occurrence() {
        // Slot 0 holds "ab" and "cd", slot 1 "ab", slot 2 "ef" and "ef".
        let ctx = PredicateContext::new("ab cd ab ef ef");
        let mut captures = HashMap::new();
        captures.insert(0, vec![make_node(0, 2), make_node(3, 5)]);
        captures.insert(1, vec![make_node(6, 8)]);
        captures.insert(2, vec![make_node(9, 11), make_node(12, 14)]);
        let differs = |capture1, capture2, value: Option<&str>| {
            let predicate = Predicate::NotEq {
                capture1,
                capture2,
                value: value.map(str::to_string),
            };
            ctx.evaluate(&predicate, &captures)
        };
        assert!(!differs(0, None, Some("ab")));
        assert!(!differs(0, None, Some("cd")));
        assert!(differs(0, None, Some("ef")));
        assert!(!differs(0, Some(1), None));
        assert!(!differs(1, Some(0), None));
        // Two equal nodes of one capture are not compared with each other.
        assert!(differs(0, Some(2), None));
    }

    #[test]
    fn test_empty_capture_slot_fails_closed() {
        let ctx = PredicateContext::new("hello");
        let mut captures: HashMap<u32, Vec<ParseNode>> = HashMap::new();
        captures.insert(0, Vec::new());

        for predicate in [
            Predicate::Match {
                capture: 0,
                regex: "hello".to_string(),
            },
            Predicate::NotMatch {
                capture: 0,
                regex: "hello".to_string(),
            },
            Predicate::Eq {
                capture1: 0,
                capture2: None,
                value: Some("hello".to_string()),
            },
            Predicate::NotEq {
                capture1: 0,
                capture2: None,
                value: Some("hello".to_string()),
            },
            Predicate::AnyOf {
                capture: 0,
                values: vec!["hello".to_string()],
            },
        ] {
            assert!(
                !ctx.evaluate(&predicate, &captures),
                "empty slot must fail closed: {predicate:?}"
            );
        }
    }
}
