//! Syntax diagnostics are collected before any typed value is constructed.
//! Even an ordinary delimiter can introduce thousands of healthy ancestors.

use super::{ParseError, ParseErrorReason};

#[cfg(feature = "pure-rust")]
type Node<'a> = &'a crate::pure_parser::ParsedNode;
#[cfg(not(feature = "pure-rust"))]
type Node<'a> = crate::tree_sitter::Node<'a>;

// FailedNode owns a Vec<ParseError>. Keep the resulting public value safe
// to format with derived Debug and to drop on a small caller stack, too.
// This bounds only nested *error groups*, never successful ancestors or
// the number of leaf diagnostics reported.
const MAX_GROUPS: usize = 32;

enum Step<'a> {
    Visit(Node<'a>),
    Finish {
        start: usize,
        end: usize,
        first: usize,
        grouped: bool,
    },
}

pub(super) fn collect(root: Node<'_>, source: &[u8], errors: &mut Vec<ParseError>) {
    let mut pending = vec![Step::Visit(root)];
    let mut groups = 0;
    while let Some(step) = pending.pop() {
        let node = match step {
            Step::Visit(node) => node,
            Step::Finish {
                start,
                end,
                first,
                grouped,
            } => {
                if grouped {
                    groups -= 1;
                } else if errors.len() > first {
                    // Keep the children in the enclosing group in source order.
                    continue;
                }
                // An error node with only healthy children still contributes
                // its own span, including at the grouping limit.
                let children = errors.split_off(first);
                errors.push(ParseError {
                    reason: ParseErrorReason::FailedNode(children),
                    start,
                    end,
                    expected: Vec::new(),
                });
                continue;
            }
        };
        let start = node.start_byte();
        let end = node.end_byte();
        if node.is_error() {
            if node.child_count() == 0 {
                let reason = match source
                    .get(start..end)
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                {
                    Some(text) if !text.is_empty() => {
                        ParseErrorReason::UnexpectedToken(text.to_owned())
                    }
                    _ => ParseErrorReason::FailedNode(Vec::new()),
                };
                errors.push(ParseError {
                    reason,
                    start,
                    end,
                    expected: Vec::new(),
                });
                continue;
            }
            let grouped = groups < MAX_GROUPS;
            if grouped {
                groups += 1;
            }
            pending.push(Step::Finish {
                start,
                end,
                first: errors.len(),
                grouped,
            });
        } else if node.is_missing() {
            let kind = node.kind().to_owned();
            errors.push(ParseError {
                reason: ParseErrorReason::MissingToken(kind.clone()),
                start,
                end,
                expected: vec![kind],
            });
            continue;
        }

        // Native has_error() walks the subtree. Calling it for every node
        // would make an error at the bottom of a chain quadratic.
        #[cfg(feature = "pure-rust")]
        pending.extend(node.children().iter().rev().map(Step::Visit));

        // Tree-sitter stores the error flag. Use one forward cursor per
        // parent, then reverse only the newly scheduled siblings.
        #[cfg(not(feature = "pure-rust"))]
        if node.has_error() {
            let first = pending.len();
            let mut cursor = node.walk();
            pending.extend(node.children(&mut cursor).map(Step::Visit));
            if let Some(siblings) = pending.get_mut(first..) {
                siblings.reverse();
            }
        }
    }
}
