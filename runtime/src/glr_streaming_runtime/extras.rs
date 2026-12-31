//! Put visible extras, such as comments, back into the selected tree.
//!
//! The driver never sees an extra, because the lexer steps over it on the way
//! to the next token. The LR engine keeps extras as children, so this restores
//! the same nodes: an extra belongs to the innermost node that has children
//! on both sides of it, and an extra at either end of the input to the root.

use super::{Readings, Scans};
use crate::external_scanner::generated::LanguageScanner;
use crate::glr_streaming_internal_lexer::is_extra_symbol;
use crate::lex::native_callback::is_separator;
use crate::pure_parser::extra::{ExtraParser, Opening};
use crate::pure_parser::{self, TSLanguage};
use crate::subtree::{ChildEdge, EdgeAlias, FIELD_NONE, Subtree, SubtreeNode};
use adze_glr_core::ts_lexer::NextToken;
use adze_ir::SymbolId;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;

/// Extras by start byte. Branches may lex the same bytes more than once.
#[derive(Default)]
pub(crate) struct SkippedExtras {
    /// End and, for a visible extra, node. The hidden ones are kept because
    /// they show where the next extra of the same reading starts.
    spans: BTreeMap<usize, (usize, Option<Arc<Subtree>>)>,
    /// Visible extras without text, such as the second half of a line
    /// continuation in Fortran. Another extra can start in the same place.
    empty: BTreeMap<usize, Arc<Subtree>>,
    any_visible: bool,
    /// Where the first hidden extra that Tree-sitter keeps as a node starts.
    /// Its lexer steps over white space instead, which leaves no node.
    first_hidden: Option<usize>,
    /// What the lexer read where its modes disagree about a text.
    pub(super) readings: Readings,
    /// What the external scanner gave, in an imported grammar.
    pub(super) scans: Scans,
    /// Length of the text, if known.
    pub(super) text_end: usize,
}

impl SkippedExtras {
    pub(crate) fn record(&mut self, language: &TSLanguage, symbol: u16, span: Range<usize>) {
        if u32::from(symbol) >= language.symbol_count || language.symbol_metadata.is_null() {
            return;
        }
        // SAFETY: `symbol < symbol_count`, and the metadata array has
        // `symbol_count` entries.
        let visible = unsafe { *language.symbol_metadata.add(usize::from(symbol)) & 0x01 != 0 };
        let (start, end) = (span.start, span.end);
        let node = visible.then(|| {
            let node = SubtreeNode {
                symbol_id: SymbolId(symbol),
                is_error: false,
                byte_range: span,
            };
            Arc::new(Subtree::new(node, Vec::new()))
        });
        self.any_visible |= visible;
        if !visible && language.is_imported() && !is_separator(language, symbol) {
            self.first_hidden = Some(self.first_hidden.map_or(start, |first| first.min(start)));
        }
        if start < end {
            self.spans.insert(start, (end, node));
        } else if let Some(node) = node {
            self.empty.insert(start, node);
        }
    }

    fn insert(&mut self, extra: Arc<Subtree>) {
        let span = extra.node.byte_range.clone();
        self.any_visible = true;
        self.spans.insert(span.start, (span.end, Some(extra)));
    }

    /// The visible extras of the reading that skipped this gap. It has them end
    /// to end from the start of the gap. An extra that starts inside one of
    /// them belongs to another reading, which stopped there.
    pub(super) fn nodes(&self, gap: Range<usize>) -> impl Iterator<Item = &Arc<Subtree>> {
        let mut at = gap.start;
        // Where the next extra without text can be. It goes before one with
        // text in the same place, and can also stand where the gap ends.
        let mut empty_at = gap.start;
        let mut done = !self.any_visible;
        std::iter::from_fn(move || {
            while !done {
                // Error recovery leaves bytes that are not an extra.
                let next = (at < gap.end).then(|| self.spans.range(at..gap.end).next());
                let next = next.flatten();
                let limit = next.map_or(gap.end, |(&start, _)| start);
                if empty_at <= limit
                    && let Some((&start, extra)) = self.empty.range(empty_at..=limit).next()
                {
                    empty_at = start + 1;
                    return Some(extra);
                }
                let Some((&start, (stop, extra))) = next else {
                    done = true;
                    break;
                };
                if *stop > gap.end {
                    at = start + 1;
                    continue;
                }
                at = (*stop).max(start + 1);
                empty_at = empty_at.max(at);
                if let Some(extra) = extra {
                    return Some(extra);
                }
            }
            None
        })
    }

    /// The extras between two trees. An extra without text goes before a token
    /// without text in the same place, so it is not in the gap `after_empty`.
    fn within(&self, gap: Range<usize>, after_empty: bool) -> impl Iterator<Item = ChildEdge> + '_ {
        let start = gap.start;
        let extras = self.nodes(gap).filter(move |extra| {
            let span = &extra.node.byte_range;
            !(after_empty && span.is_empty() && span.start == start)
        });
        extras.map(|extra| ChildEdge {
            subtree: Arc::clone(extra),
            field_id: FIELD_NONE,
            // No rule names an extra, whatever its place among the children.
            alias: EdgeAlias::Resolved(None),
            is_extra: true,
        })
    }

    /// Restore the extras between the children of one node. A child without
    /// tokens was reduced after the parser had passed the extra, so it follows.
    /// An empty token has its own place, and extras can come after it.
    pub(super) fn between(
        &self,
        language: &TSLanguage,
        children: Vec<ChildEdge>,
    ) -> Vec<ChildEdge> {
        if !self.any_visible || children.len() < 2 {
            return children;
        }
        let mut result = Vec::with_capacity(children.len());
        let mut end = None;
        let mut after_empty = false;
        let mut empty = Vec::new();
        for child in children {
            let span = child.subtree.node.byte_range.clone();
            if span.is_empty() && !has_token(language, &child.subtree) {
                empty.push(child);
                continue;
            }
            if let Some(end) = end {
                result.extend(self.within(end..span.start, after_empty));
            }
            result.append(&mut empty);
            end = Some(span.end);
            after_empty = ends_empty(language, &child.subtree);
            result.push(child);
        }
        if let (Some(end), Some(last)) = (end, empty.last()) {
            // The parent goes on from the last child, so take all of them here.
            result.extend(self.within(end..last.subtree.node.byte_range.start, after_empty));
        }
        result.append(&mut empty);
        result
    }

    /// Restore the extras around the whole tree and widen the root over them.
    /// Like the root of the LR engine, it always reaches the end of the input.
    pub(super) fn around(
        &self,
        language: &TSLanguage,
        root: Arc<Subtree>,
        input: usize,
    ) -> Arc<Subtree> {
        let span = root.node.byte_range.clone();
        let before: Vec<_> = self.within(0..span.start, false).collect();
        let after: Vec<_> = {
            let after_empty = self.any_visible && ends_empty(language, &root);
            self.within(span.end..input, after_empty).collect()
        };
        let hidden = self.first_hidden.filter(|&first| first < span.start);
        if before.is_empty() && after.is_empty() && hidden.is_none() && span.end >= input {
            return root;
        }
        let mut root = Arc::unwrap_or_clone(root);
        let first = before.first();
        let first = first.map(|edge| edge.subtree.node.byte_range.start);
        let start = first.into_iter().chain(hidden).fold(span.start, usize::min);
        root.node.byte_range = start..span.end.max(input);
        root.children = before
            .into_iter()
            .chain(std::mem::take(&mut root.children))
            .chain(after)
            .collect();
        Arc::new(root)
    }
}

/// Whether the last token of `tree` has no text, or `tree` has no token.
fn ends_empty(language: &TSLanguage, tree: &Subtree) -> bool {
    if !tree.node.byte_range.is_empty() && tree.children.is_empty() {
        return false;
    }
    let mut pending = vec![tree];
    while let Some(tree) = pending.pop() {
        if !tree.node.byte_range.is_empty() && tree.children.is_empty() {
            return false;
        }
        if is_token(language, tree) {
            return true;
        }
        pending.extend(tree.children.iter().map(|edge| &*edge.subtree));
    }
    true
}

fn is_token(language: &TSLanguage, tree: &Subtree) -> bool {
    let terminals = language.token_count + language.external_token_count;
    tree.children.is_empty() && u32::from(tree.node.symbol_id.0) < terminals
}

/// Whether `tree` holds a token. Only called for trees without text.
fn has_token(language: &TSLanguage, tree: &Subtree) -> bool {
    let mut pending = vec![tree];
    while let Some(tree) = pending.pop() {
        if is_token(language, tree) {
            return true;
        }
        pending.extend(tree.children.iter().map(|edge| &*edge.subtree));
    }
    false
}

struct LexedExtra {
    opening: Opening,
    end: usize,
    /// States of the scanner before and after it.
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
}

/// The extras of one parse, shared by the lexer and the external scanner.
pub(crate) struct ExtraReader {
    language: &'static TSLanguage,
    parser: RefCell<ExtraParser>,
    /// What [`Self::opens`] found for each symbol. Finding out takes a look at
    /// every rule, and each token of an extra asks.
    openers: RefCell<HashMap<u16, bool>>,
    /// State from which the scanner last began a scan.
    scanner: RefCell<Option<Vec<u8>>>,
    /// The last extra with parts that the lexer found.
    latest: RefCell<Option<LexedExtra>>,
    skipped: RefCell<SkippedExtras>,
    /// Whether a choice between finished trees can ask what the scanner found.
    notes_scans: bool,
}

impl ExtraReader {
    pub(super) fn new(language: &'static TSLanguage) -> Self {
        Self {
            language,
            parser: RefCell::new(ExtraParser::new(language)),
            openers: RefCell::default(),
            scanner: RefCell::default(),
            latest: RefCell::default(),
            skipped: RefCell::default(),
            notes_scans: true,
        }
    }

    /// For a parse that ends with one tree.
    pub(super) fn without_scans(mut self) -> Self {
        self.notes_scans = false;
        self
    }

    /// Whether `symbol` opens an extra with parts.
    pub(super) fn opens(&self, symbol: u16) -> bool {
        let find = || self.parser.borrow().opens(symbol);
        *self.openers.borrow_mut().entry(symbol).or_insert_with(find)
    }

    pub(super) fn take_skipped(&self) -> SkippedExtras {
        self.skipped.take()
    }

    /// The state last [`Self::restored`], if scans from it matter later.
    pub(crate) fn state(&self) -> Option<Vec<u8>> {
        if !self.notes_scans || !self.language.is_imported() {
            return None;
        }
        self.scanner.borrow().clone()
    }

    /// Note what a scan from the state `before` found.
    pub(crate) fn noted(
        &self,
        at: usize,
        before: &[u8],
        asked: &[bool],
        found: Option<(NextToken, &[u8])>,
    ) {
        let scans = &mut self.skipped.borrow_mut().scans;
        scans.note(at, before, asked, found);
    }

    /// Note the state that the next scan starts from.
    pub(crate) fn restored(&self, scanner: &[u8]) {
        *self.scanner.borrow_mut() = Some(scanner.to_vec());
    }

    /// Record the extra that begins with a token of the lexer, and return
    /// where it ends. `None` means that the text is no complete extra.
    pub(super) fn lexed(&self, input: &str, symbol: u16, range: Range<usize>) -> Option<usize> {
        if !self.opens(symbol) {
            let end = range.end;
            self.skipped
                .borrow_mut()
                .record(self.language, symbol, range);
            return Some(end);
        }
        let before = self.scanner.borrow().clone();
        let mut after = before.clone();
        let opening = Opening {
            symbol,
            range,
            is_external: false,
        };
        let end = self.read(input, &opening, &mut after)?;
        *self.latest.borrow_mut() = Some(LexedExtra {
            opening,
            end,
            before,
            after,
        });
        Some(end)
    }

    /// The state that follows `before` once a branch skips the extra at
    /// `span`. The driver keeps scanner states for scanned tokens only, so it
    /// asks for this one. `None` means that the state stays the same.
    pub(crate) fn state_after(
        &self,
        input: &str,
        span: Range<usize>,
        before: &[u8],
    ) -> Option<Vec<u8>> {
        let latest = self.latest.borrow();
        let extra = latest
            .as_ref()
            .filter(|extra| extra.opening.range.start == span.start && extra.end == span.end)?;
        let after = if extra.before.as_deref() == Some(before) {
            extra.after.clone()
        } else {
            // Another branch met the same extra in a state of its own.
            let mut state = Some(before.to_vec());
            self.read(input, &extra.opening, &mut state)?;
            state
        };
        after.filter(|after| after != before)
    }

    /// As [`Self::lexed`], for a token that `scanner` just found. The scanner
    /// goes on to the end of an extra with parts. Any other token ends where
    /// it did.
    pub(crate) fn scanned(
        &self,
        input: &str,
        symbol: u16,
        range: Range<usize>,
        scanner: &mut LanguageScanner<'_>,
    ) -> Option<usize> {
        if !self.opens(symbol) {
            let end = range.end;
            if is_extra_symbol(self.language, symbol) {
                self.skipped
                    .borrow_mut()
                    .record(self.language, symbol, range);
            }
            return Some(end);
        }
        let mut state = Some(scanner.save().ok()?);
        let opening = Opening {
            symbol,
            range,
            is_external: true,
        };
        let end = self.read(input, &opening, &mut state)?;
        scanner.restore(&state?).ok()?;
        Some(end)
    }

    fn read(&self, input: &str, opening: &Opening, scanner: &mut Option<Vec<u8>>) -> Option<usize> {
        let tree = self.parser.borrow_mut().parse(input, opening, scanner)?;
        let end = tree.end_byte;
        self.skipped.borrow_mut().insert(converted(tree));
        Some(end)
    }
}

/// Convert a finished node of the LR engine. Its depth follows the input, so
/// this keeps its own stack.
fn converted(root: pure_parser::Subtree) -> Arc<Subtree> {
    struct Frame {
        edge: (u16, EdgeAlias, bool),
        node: SubtreeNode,
        ahead: std::vec::IntoIter<pure_parser::Subtree>,
        done: Vec<ChildEdge>,
    }
    let open = |tree: pure_parser::Subtree| {
        let alias = tree.display_alias.map(|alias| SymbolId(alias.get()));
        Frame {
            edge: (
                tree.field_id.unwrap_or(FIELD_NONE),
                alias.map_or(EdgeAlias::Resolved(None), EdgeAlias::Column),
                tree.is_extra,
            ),
            node: SubtreeNode {
                symbol_id: SymbolId(tree.symbol),
                is_error: tree.is_error,
                byte_range: tree.start_byte..tree.end_byte,
            },
            done: Vec::with_capacity(tree.children.len()),
            ahead: tree.children.into_iter(),
        }
    };
    let mut parents = Vec::new();
    let mut frame = open(root);
    loop {
        if let Some(child) = frame.ahead.next() {
            parents.push(std::mem::replace(&mut frame, open(child)));
            continue;
        }
        let subtree = Arc::new(Subtree::new_with_fields(frame.node, frame.done));
        let Some(parent) = parents.pop() else {
            return subtree;
        };
        let (field_id, alias, is_extra) = frame.edge;
        frame = parent;
        frame.done.push(ChildEdge {
            subtree,
            field_id,
            alias,
            is_extra,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skipped<const N: usize>(spans: [(usize, usize, Option<u16>); N]) -> SkippedExtras {
        let extra = |(start, end, id): (usize, usize, Option<u16>)| {
            let node = id.map(|id| {
                let node = SubtreeNode {
                    symbol_id: SymbolId(id),
                    is_error: false,
                    byte_range: start..end,
                };
                Arc::new(Subtree::new(node, Vec::new()))
            });
            (start, (end, node))
        };
        SkippedExtras {
            empty: BTreeMap::new(),
            text_end: 0,
            spans: spans.map(extra).into(),
            any_visible: true,
            first_hidden: None,
            readings: Readings::default(),
            scans: Scans::default(),
        }
    }

    #[test]
    fn an_extra_goes_before_the_empty_children_that_follow_it() {
        const TOKEN: u16 = 1;
        const RULE: u16 = 20;
        const NOTE: u16 = 7;
        let node = |symbol, range: Range<usize>, children| {
            let node = SubtreeNode {
                symbol_id: SymbolId(symbol),
                is_error: false,
                byte_range: range,
            };
            ChildEdge::new_without_field(Arc::new(Subtree::new(node, children)))
        };
        let language = crate::pure_parser::work_budget_tests::eof_unwind_language();
        assert!(u32::from(TOKEN) < language.token_count);
        assert!(u32::from(RULE) >= language.token_count + language.external_token_count);
        let token = |range| node(TOKEN, range, Vec::new());
        let empty = |at| node(RULE, at..at, Vec::new());
        let extras = skipped([(1, 2, Some(NOTE)), (3, 4, Some(NOTE))]);
        let check_in =
            |extras: &SkippedExtras, children: Vec<ChildEdge>, expected: &[(u16, Range<usize>)]| {
                let children = extras.between(language, children);
                let found: Vec<_> = children
                    .iter()
                    .map(|edge| &edge.subtree.node)
                    .map(|node| (node.symbol_id.0, node.byte_range.clone()))
                    .collect();
                assert_eq!(found, expected);
            };
        let check = |children, expected: &[_]| check_in(&extras, children, expected);
        check(
            vec![token(0..1), empty(2)],
            &[(TOKEN, 0..1), (NOTE, 1..2), (RULE, 2..2)],
        );
        check(
            vec![token(0..1), empty(3), token(2..3), empty(4)],
            &[
                (TOKEN, 0..1),
                (NOTE, 1..2),
                (RULE, 3..3),
                (TOKEN, 2..3),
                (NOTE, 3..4),
                (RULE, 4..4),
            ],
        );
        check(
            vec![token(0..1), empty(1), empty(3)],
            &[(TOKEN, 0..1), (NOTE, 1..2), (RULE, 1..1), (RULE, 3..3)],
        );
        // The parent restores an extra after an empty child.
        check(vec![token(0..1), empty(1)], &[(TOKEN, 0..1), (RULE, 1..1)]);
        // An empty token stays where the parser read it, alone or in a rule.
        check(
            vec![token(0..1), token(1..1), token(2..3)],
            &[(TOKEN, 0..1), (TOKEN, 1..1), (NOTE, 1..2), (TOKEN, 2..3)],
        );
        check(
            vec![
                token(0..1),
                node(RULE, 1..1, vec![token(1..1).subtree]),
                token(2..3),
            ],
            &[(TOKEN, 0..1), (RULE, 1..1), (NOTE, 1..2), (TOKEN, 2..3)],
        );
        check(
            vec![token(0..1), empty(2), token(2..2), token(2..3)],
            &[
                (TOKEN, 0..1),
                (NOTE, 1..2),
                (RULE, 2..2),
                (TOKEN, 2..2),
                (TOKEN, 2..3),
            ],
        );

        // One extra without text in front of an empty token, alone or in a rule.
        let mut extras = skipped([]);
        extras.any_visible = true;
        extras.empty = BTreeMap::from([(1, node(NOTE, 1..1, Vec::new()).subtree)]);
        let expected = [(TOKEN, 0..1), (NOTE, 1..1), (TOKEN, 1..1), (TOKEN, 1..2)];
        let children = vec![token(0..1), token(1..1), token(1..2)];
        check_in(&extras, children, &expected);
        let rule = node(RULE, 1..1, vec![token(1..1).subtree]);
        check_in(
            &extras,
            vec![token(0..1), rule, token(1..2)],
            &[(TOKEN, 0..1), (NOTE, 1..1), (RULE, 1..1), (TOKEN, 1..2)],
        );
        let root = extras.around(language, token(1..1).subtree, 1);
        assert_eq!(root.children.len(), 1);
    }

    #[test]
    fn an_extra_inside_another_one_belongs_to_a_different_reading() {
        let found = |extras: &SkippedExtras, gap: Range<usize>| {
            let nodes = extras
                .within(gap, false)
                .map(|edge| edge.subtree.node.clone());
            nodes
                .map(|node| (node.symbol_id.0, node.byte_range))
                .collect::<Vec<_>>()
        };
        // `a<b<//*c*/`: one reading takes `<` and a line comment, another takes
        // `</` and finds a block comment one byte later.
        let extras = skipped([(4, 10, Some(7)), (5, 10, Some(8)), (10, 12, Some(8))]);
        assert_eq!(found(&extras, 4..12), [(7, 4..10), (8, 10..12)]);
        assert_eq!(found(&extras, 5..12), [(8, 5..10), (8, 10..12)]);
        // `x</*//*/ //right`: one reading takes `<`, a hidden block comment and
        // a line comment. Another takes `</*` and a longer line comment.
        let extras = skipped([
            (2, 8, None),
            (4, 16, Some(7)),
            (8, 9, None),
            (9, 16, Some(7)),
        ]);
        assert_eq!(found(&extras, 2..17), [(7, 9..16)]);
        assert_eq!(found(&extras, 4..17), [(7, 4..16)]);
    }
}
