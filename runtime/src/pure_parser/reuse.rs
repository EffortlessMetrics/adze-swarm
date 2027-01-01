//! Reuse of an earlier syntax tree after an edit.
//!
//! An LR parser that starts in a given state and reads given bytes always
//! builds the same node. Each node therefore remembers the parser state
//! beneath it, the state it led to, and how far past its end the lexer
//! looked. The node can stand in for its text wherever all three still hold.
//! In a language with immediate tokens it also remembers whether whitespace
//! came before it.
//!
//! Two methods share that rule.
//!
//! - [`Parser::reparse_piece`] parses again only a small node around the
//!   edit. When the parser leaves that node in its old state, everything
//!   that follows would repeat exactly, so the rest of the tree is kept.
//! - Otherwise the whole input is parsed, taking each unchanged subtree in
//!   one step as the parser reaches it.
//!
//! Both read the old tree by reference and log how they walked it. The tree
//! is taken apart only once the new parse is known to stand, by replaying
//! that log, so kept nodes are moved and never copied.

use super::helpers::subtree_to_node_with;
use super::timeout::ParseTimeout;
use super::types::{ParsedNode, StackEntry, Subtree};
use super::{Parser, Point, TSLanguage, TSStateId, TSSymbol};
use crate::lex::native_callback::LexContext;
use std::num::NonZeroU16;
use std::rc::Rc;

/// A state number that no parser reaches, for a node that must be rebuilt.
const NEVER: TSStateId = TSStateId::MAX;
/// State mismatches to look through before lexing instead. This bounds the
/// work on a long chain of nodes that all start at one position.
const MAX_STATE_MISMATCHES: usize = 32;

/// What a node needs to stand in for its text in a later parse.
#[derive(Debug, Clone)]
pub(crate) struct NodeReuse {
    /// State beneath the node, and the state after it was pushed.
    pub(super) before: TSStateId,
    pub(super) after: TSStateId,
    /// The name and field it had before its parent assigned any.
    pub(super) field_id: Option<u16>,
    pub(super) display_alias: Option<NonZeroU16>,
    /// The hidden rule it had replaced, which its parent may bring back.
    pub(super) promoted_from: Option<TSSymbol>,
    /// Bytes past the node's end that decided it. `u32::MAX` is unknown.
    pub(super) ahead: u32,
    /// Extras skipped after the node before the parser completed it.
    pub(super) gap: u32,
    /// Whether whitespace came right before it, in a language that has
    /// immediate tokens. Such a language could not repeat it elsewhere.
    pub(super) separated: bool,
    /// Nodes in this subtree.
    pub(super) nodes: u32,
    /// Nonzero while this stands for a node taken from an earlier tree: its
    /// one-based place among those nodes, which still own their children.
    pub(super) kept: u32,
    /// Present on the root of a finished parse only.
    pub(super) whole: Option<Rc<WholeParse>>,
}

impl NodeReuse {
    pub(super) fn new(before: TSStateId, after: TSStateId) -> Self {
        Self {
            before,
            after,
            field_id: None,
            display_alias: None,
            promoted_from: None,
            ahead: u32::MAX,
            gap: 0,
            separated: false,
            nodes: 1,
            kept: 0,
            whole: None,
        }
    }

    /// A node that must be parsed again, standing for an earlier one.
    pub(super) fn unusable(kept: u32) -> Self {
        Self {
            kept,
            ..Self::new(NEVER, NEVER)
        }
    }

    /// Its children changed after it was built, so no parser state repeats it.
    pub(super) fn rebuild_always(&mut self, nodes: u32) {
        self.before = NEVER;
        self.nodes = nodes;
    }

    /// `settled` is one past the last byte that decided a node ending at `end`.
    pub(super) fn ahead_of(end: usize, settled: usize) -> u32 {
        u32::try_from(settled.saturating_sub(end)).unwrap_or(u32::MAX)
    }
}

/// The input that produced a tree.
#[derive(Debug)]
pub(super) struct WholeParse {
    language: *const TSLanguage,
    context: LexContext,
    /// Source bytes followed by the lexer's sentinel.
    input: Vec<u8>,
    /// No syntax error was reported.
    clean: bool,
    /// One past the last byte that decided the white space before the root,
    /// which no node of the tree covers.
    lead: usize,
}

impl WholeParse {
    fn source(&self) -> &[u8] {
        self.input.split_last().map_or(&[], |(_, source)| source)
    }
}

/// Work avoided by one parse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ReuseSummary {
    /// Nodes of the new tree carried over from the old one.
    pub(crate) reused_nodes: usize,
}

/// One replaced byte range, found by comparing the two texts.
#[derive(Debug, Clone, Copy)]
struct Change {
    start: usize,
    old_end: usize,
    new_end: usize,
    /// Old positions up to here share the row on which the edit ended.
    same_row_until: usize,
    rows: u32,
    columns: u32,
}

impl Change {
    fn between(old: &[u8], new: &[u8]) -> Self {
        let start = common_prefix(old, new);
        let (old_tail, new_tail) = (
            old.get(start..).unwrap_or_default(),
            new.get(start..).unwrap_or_default(),
        );
        let kept = common_suffix(old_tail, new_tail);
        let old_end = old.len() - kept;
        let new_end = new.len() - kept;
        let newlines = |text: &[u8], end: usize| {
            text.get(start..end)
                .unwrap_or_default()
                .iter()
                .filter(|byte| **byte == b'\n')
                .count() as u32
        };
        let column = |text: &[u8], end: usize| {
            let head = text.get(..end).unwrap_or_default();
            head.iter().rev().take_while(|byte| **byte != b'\n').count() as u32
        };
        let same_row_until = old
            .get(old_end..)
            .and_then(|tail| tail.iter().position(|byte| *byte == b'\n'))
            .map_or(usize::MAX, |offset| old_end + offset);
        Self {
            start,
            old_end,
            new_end,
            same_row_until,
            rows: newlines(new, new_end).wrapping_sub(newlines(old, old_end)),
            columns: column(new, new_end).wrapping_sub(column(old, old_end)),
        }
    }

    fn is_empty(&self) -> bool {
        self.start == self.old_end && self.start == self.new_end
    }

    /// The new place of an old position at or after the edit. Positions are
    /// public fields, so a tree changed by hand can hold any number.
    fn moved(&self, position: usize) -> usize {
        position
            .saturating_sub(self.old_end)
            .saturating_add(self.new_end)
    }

    /// The old place of a new position that lies outside the edit.
    fn old_position(&self, position: usize) -> Option<usize> {
        if position >= self.new_end {
            Some(position - self.new_end + self.old_end)
        } else {
            (position < self.start).then_some(position)
        }
    }

    fn moved_point(&self, position: usize, mut point: Point) -> Point {
        point.row = point.row.wrapping_add(self.rows);
        if position <= self.same_row_until {
            point.column = point.column.wrapping_add(self.columns);
        }
        point
    }

    fn moves_nothing(&self) -> bool {
        self.old_end == self.new_end && self.rows == 0 && self.columns == 0
    }

    /// Whether the text that decided this node is unchanged. Lexers only read
    /// forward, so a node after the edit saw the same bytes to the end.
    fn spares(&self, node: &ParsedNode, reuse: &NodeReuse) -> bool {
        node.start_byte >= self.old_end || self.decided_before(node, reuse)
    }

    /// Whether only text before the edit decided this node. An empty node at
    /// an insertion starts after the old text, but the new text comes next.
    fn decided_before(&self, node: &ParsedNode, reuse: &NodeReuse) -> bool {
        reuse.ahead != u32::MAX && node.end_byte.saturating_add(reuse.ahead as usize) <= self.start
    }

    fn move_node(&self, node: &mut ParsedNode) {
        node.start_point = self.moved_point(node.start_byte, node.start_point);
        node.end_point = self.moved_point(node.end_byte, node.end_point);
        node.start_byte = self.moved(node.start_byte);
        node.end_byte = self.moved(node.end_byte);
    }

    /// Move a subtree that starts at or after the edit.
    fn move_subtree(&self, node: &mut ParsedNode) {
        if self.moves_nothing() || node.start_byte < self.old_end {
            return;
        }
        self.move_node(node);
        let mut pending = vec![node];
        while let Some(node) = pending.pop() {
            for child in &mut node.children {
                self.move_node(child);
                if !child.children.is_empty() {
                    pending.push(child);
                }
            }
        }
    }
}

const CHUNK: usize = 64;

fn common_prefix(left: &[u8], right: &[u8]) -> usize {
    let chunks = left
        .chunks_exact(CHUNK)
        .zip(right.chunks_exact(CHUNK))
        .take_while(|(left, right)| left == right)
        .count()
        * CHUNK;
    let tail = left.iter().zip(right).skip(chunks);
    chunks + tail.take_while(|(left, right)| left == right).count()
}

fn common_suffix(left: &[u8], right: &[u8]) -> usize {
    let chunks = left
        .rchunks_exact(CHUNK)
        .zip(right.rchunks_exact(CHUNK))
        .take_while(|(left, right)| left == right)
        .count()
        * CHUNK;
    let tail = left.iter().rev().zip(right.iter().rev()).skip(chunks);
    chunks + tail.take_while(|(left, right)| left == right).count()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Replace the node by its children.
    Open,
    /// The node is not needed.
    Drop,
    /// Keep the node.
    Keep,
}

/// A subtree the parser can push in place of lexing its text.
pub(super) struct Found {
    pub(super) node: Subtree,
    /// Extras between the node and the parser's next position.
    pub(super) pending: Vec<Subtree>,
    pub(super) state: TSStateId,
    pub(super) position: usize,
    pub(super) point: Point,
    /// One past the last byte that decided the node, or `usize::MAX`.
    pub(super) settled: usize,
}

/// Walks the old tree in source order, alongside the parser.
pub(super) struct Cursor<'a> {
    /// Nodes still ahead, nearest last.
    ahead: Vec<&'a ParsedNode>,
    steps: Vec<Step>,
    change: Change,
    kept: u32,
    kept_nodes: usize,
}

impl<'a> Cursor<'a> {
    fn new(node: &'a ParsedNode, change: Change) -> Self {
        Self {
            ahead: vec![node],
            steps: Vec::new(),
            change,
            kept: 0,
            kept_nodes: 0,
        }
    }

    fn step(&mut self, step: Step) {
        if let Some(node) = self.ahead.pop() {
            self.steps.push(step);
            if step == Step::Open {
                self.ahead.extend(node.children.iter().rev());
            }
        }
    }

    /// The largest old node that a parser in `state` would rebuild exactly
    /// from the text at `position`. `separated` tells whether whitespace came
    /// right before, see [`NodeReuse::separated`].
    pub(super) fn find(
        &mut self,
        state: TSStateId,
        separated: bool,
        position: usize,
    ) -> Option<Found> {
        let position = self.change.old_position(position)?;
        // Pass what lies before the parser.
        loop {
            let node = *self.ahead.last()?;
            if node.start_byte > position {
                return None;
            }
            if node.end_byte <= position {
                self.step(Step::Drop);
            } else if node.start_byte < position {
                self.step(Step::Open);
            } else {
                break;
            }
        }
        // Several nested nodes can start here. The state may change before
        // the parser moves on, so open nodes only once one of them fits.
        let mut node = *self.ahead.last()?;
        let mut unopened = 0;
        let mut mismatches = 0;
        let reuse = loop {
            if node.is_extra || node.start_byte != position {
                return None;
            }
            match node.reuse.as_deref() {
                Some(reuse) if reuse.before != NEVER && self.change.spares(node, reuse) => {
                    if reuse.before == state && reuse.separated == separated {
                        break reuse;
                    }
                    mismatches += 1;
                    if mismatches > MAX_STATE_MISMATCHES {
                        return None;
                    }
                }
                // This node cannot be used in any state.
                _ if mismatches == 0 => {
                    self.open_at(position);
                    node = *self.ahead.last()?;
                    continue;
                }
                _ => {}
            }
            node = node
                .children
                .iter()
                .find(|child| child.end_byte > position)?;
            unopened += 1;
        };
        for _ in 0..unopened {
            self.open_at(position);
        }
        self.keep(node, reuse)
    }

    /// Open the nearest node and pass its empty children at `position`.
    fn open_at(&mut self, position: usize) {
        self.step(Step::Open);
        while self
            .ahead
            .last()
            .is_some_and(|node| node.end_byte <= position)
        {
            self.step(Step::Drop);
        }
    }

    fn keep(&mut self, node: &ParsedNode, reuse: &NodeReuse) -> Option<Found> {
        let resume = node.end_byte.saturating_add(reuse.gap as usize);
        // The extras skipped before this node was completed follow it.
        let mut pending = Vec::new();
        let mut end = node.end_byte;
        for extra in self.ahead.iter().rev().skip(1) {
            if end == resume {
                break;
            }
            if !extra.is_extra || extra.start_byte != end || extra.reuse.is_none() {
                return None;
            }
            end = extra.end_byte;
            pending.push(self.placed(extra));
        }
        if end != resume {
            return None;
        }
        self.step(Step::Keep);
        self.kept += 1;
        self.kept_nodes += reuse.nodes as usize + pending.len();
        for _ in &pending {
            self.step(Step::Drop);
        }
        let mut kept = self.placed(node);
        kept.field_id = reuse.field_id;
        kept.display_alias = reuse.display_alias;
        kept.promoted_from = reuse.promoted_from;
        kept.reuse.as_mut()?.kept = self.kept;
        let point = pending
            .last()
            .map_or(kept.end_point, |extra| extra.end_point);
        let position = kept.end_byte.saturating_add(reuse.gap as usize);
        let settled = if reuse.ahead == u32::MAX {
            usize::MAX
        } else {
            kept.end_byte.saturating_add(reuse.ahead as usize)
        };
        Some(Found {
            node: kept,
            pending,
            state: reuse.after,
            position,
            point,
            settled,
        })
    }

    /// The node itself, without children, at its place in the new text.
    fn placed(&self, node: &ParsedNode) -> Subtree {
        let mut placed = Subtree {
            symbol: node.symbol,
            children: Vec::new(),
            start_byte: node.start_byte,
            end_byte: node.end_byte,
            start_point: node.start_point,
            end_point: node.end_point,
            is_extra: node.is_extra,
            is_error: node.is_error,
            is_missing: node.is_missing,
            display_alias: node.display_alias,
            field_id: node.field_id,
            promoted_from: None,
            reuse: node.reuse.clone(),
        };
        if let Some(reuse) = placed.reuse.as_deref_mut() {
            reuse.whole = None;
        }
        if node.start_byte >= self.change.old_end {
            placed.start_byte = self.change.moved(node.start_byte);
            placed.end_byte = self.change.moved(node.end_byte);
            placed.start_point = self.change.moved_point(node.start_byte, node.start_point);
            placed.end_point = self.change.moved_point(node.end_byte, node.end_point);
        }
        placed
    }
}

/// Take apart an owned copy of the tree that produced `steps`.
fn replay(root: ParsedNode, steps: &[Step], change: &Change) -> Vec<Option<ParsedNode>> {
    let mut ahead = vec![root];
    let mut kept = Vec::new();
    for step in steps {
        let Some(mut node) = ahead.pop() else { break };
        match step {
            Step::Drop => {}
            Step::Open => ahead.extend(std::mem::take(&mut node.children).into_iter().rev()),
            Step::Keep => {
                change.move_subtree(&mut node);
                kept.push(Some(node));
            }
        }
    }
    kept
}

/// Where a partial parse has to arrive for the rest of the tree to stand.
pub(super) struct Goal {
    pub(super) state: TSStateId,
    pub(super) position: usize,
}

/// A node to parse again, and the way to it from the root.
struct Piece<'a> {
    node: &'a ParsedNode,
    reuse: &'a NodeReuse,
    path: Vec<usize>,
}

/// Every node around the edit that nothing before it depends on, outermost
/// first.
fn pieces<'a>(root: &'a ParsedNode, change: &Change) -> Vec<(&'a ParsedNode, usize)> {
    let mut found = vec![(root, 0)];
    let mut node = root;
    'down: loop {
        for (index, child) in node.children.iter().enumerate() {
            if child.start_byte <= change.start
                && change.old_end <= child.end_byte
                && child.start_byte < child.end_byte
            {
                if child.is_extra {
                    break 'down;
                }
                found.push((child, index));
                node = child;
                continue 'down;
            }
            if !child
                .reuse
                .as_deref()
                .is_some_and(|reuse| change.decided_before(child, reuse))
            {
                break 'down;
            }
        }
        break;
    }
    found
}

/// Whether the extras after a new piece are the ones that followed the old
/// node. Those stay where they are, outside the piece.
fn same_extras(root: &ParsedNode, piece: &Piece<'_>, new: &[Subtree], change: &Change) -> bool {
    let resume = piece.node.end_byte.saturating_add(piece.reuse.gap as usize);
    let mut levels = Vec::with_capacity(piece.path.len());
    let mut parent = root;
    for &index in &piece.path {
        let Some(child) = parent.children.get(index) else {
            return false;
        };
        levels.push(parent.children.get(index + 1..).unwrap_or_default());
        parent = child;
    }
    let mut end = piece.node.end_byte;
    let mut new = new.iter();
    for old in levels.into_iter().rev().flatten() {
        if end == resume {
            break;
        }
        let same = old.is_extra
            && old.start_byte == end
            && new.next().is_some_and(|new| {
                new.is_extra
                    && new.symbol == old.symbol
                    && new.start_byte == change.moved(old.start_byte)
                    && new.end_byte == change.moved(old.end_byte)
            });
        if !same {
            return false;
        }
        end = old.end_byte;
    }
    end == resume && new.next().is_none()
}

/// Whether a new piece can take the old node's place.
fn fits(root: &ParsedNode, piece: &Piece<'_>, entry: &StackEntry, change: &Change) -> bool {
    let Some(new) = &entry.subtree else {
        return false;
    };
    let Some(reuse) = new.reuse.as_deref() else {
        return false;
    };
    // A parent treats a node with a field of its own differently from one
    // without.
    let field = reuse.field_id == piece.reuse.field_id;
    // The parent gave the old node a name, or left its own. When it left its
    // own, a different one here is not ours to resolve.
    let alias = piece.node.display_alias != piece.reuse.display_alias
        || reuse.display_alias == piece.reuse.display_alias;
    field
        && alias
        && reuse.promoted_from == piece.reuse.promoted_from
        && new.start_byte == piece.node.start_byte
        && new.end_byte == change.moved(piece.node.end_byte)
        && same_extras(root, piece, &entry.pending, change)
}

impl Parser {
    /// Parse `source`, keeping what an earlier parse of `old_source` already
    /// established. The result equals a parse from scratch.
    pub(crate) fn parse_reusing(
        &mut self,
        source: &[u8],
        context: LexContext,
        old: Option<(ParsedNode, &[u8])>,
    ) -> (super::ParseResult, ReuseSummary) {
        let none = ReuseSummary::default();
        let Some(language) = self.language() else {
            return (self.parse_bytes_plain(source, context), none);
        };
        // A scanner callback can read its column and keep state of its own.
        // Neither is part of what a node remembers.
        if language.external_scanner.scan.is_some() {
            return (self.parse_bytes_plain(source, context), none);
        }
        let timeout = ParseTimeout::start(self.timeout_micros);
        self.start(source, context);

        let old = old.and_then(|(root, text)| {
            let whole = Rc::clone(root.reuse.as_ref()?.whole.as_ref()?);
            let usable = std::ptr::eq(whole.language, language)
                && whole.context == context
                && whole.source() == text;
            usable.then_some((root, whole))
        });
        let Some((root, whole)) = old else {
            let run = self.run(language, source, None, None, &timeout);
            return (self.finish(run, Vec::new(), language, context), none);
        };
        let change = Change::between(whole.source(), source);

        // The shortcuts report no errors, so they need a tree without any,
        // and must still honor a parse that was cancelled before it began.
        let mut root = root;
        // A piece keeps everything before it, but the tree does not show the
        // white space or byte order mark in front of its root.
        let same_lead = change.start >= whole.lead
            && language.text_start(whole.source()) == language.text_start(source);
        if whole.clean && !timeout.expired() && !self.cancelled() {
            if change.is_empty() {
                let reused_nodes = root.reuse.as_ref().map_or(0, |r| r.nodes as usize);
                self.discard_stack_iteratively();
                self.lexer = None;
                let result = super::ParseResult {
                    root: Some(root),
                    errors: Vec::new(),
                };
                return (result, ReuseSummary { reused_nodes });
            }
            if same_lead {
                match self.reparse_piece(language, source, root, &change, &timeout) {
                    Ok((mut root, summary)) => {
                        self.discard_stack_iteratively();
                        self.mark_whole(&mut root, language, context, true, whole.lead);
                        let result = super::ParseResult {
                            root: Some(root),
                            errors: Vec::new(),
                        };
                        return (result, summary);
                    }
                    Err(unchanged) => root = *unchanged,
                }
            }
        }

        let mut cursor = Cursor::new(&root, change);
        let run = self.run(language, source, None, Some(&mut cursor), &timeout);
        let Cursor {
            steps, kept_nodes, ..
        } = cursor;
        // A parse that gave no tree kept nothing, however far it got.
        let (kept, reused_nodes) = if run.root.is_some() {
            (replay(root, &steps, &change), kept_nodes)
        } else {
            (Vec::new(), 0)
        };
        let summary = ReuseSummary { reused_nodes };
        (self.finish(run, kept, language, context), summary)
    }

    /// Parse one small node around the edit and leave the rest of the tree in
    /// place. Returns the tree untouched when no such node works out.
    fn reparse_piece(
        &mut self,
        language: &'static TSLanguage,
        source: &[u8],
        root: ParsedNode,
        change: &Change,
        timeout: &ParseTimeout,
    ) -> Result<(ParsedNode, ReuseSummary), Box<ParsedNode>> {
        let around = pieces(&root, change);
        let mut depth = around.len();
        let mut stride = 1;
        // Bytes that failed attempts went through.
        let mut spent = 0usize;
        let mut found = None;
        while depth > 0 {
            let Some(&(node, _)) = around.get(depth - 1) else {
                break;
            };
            if let Some(reuse) = node.reuse.as_deref()
                && reuse.before != NEVER
            {
                // An edit such as an open bracket fails every piece at the
                // end of the input. Give up before that costs a full parse.
                let size = node.end_byte.saturating_sub(node.start_byte);
                if spent > 0 && spent.saturating_add(size) > source.len() {
                    break;
                }
                let path = around.iter().take(depth).skip(1).map(|(_, index)| *index);
                let piece = Piece {
                    node,
                    reuse,
                    path: path.collect(),
                };
                match self.try_piece(language, source, &root, &piece, change, timeout) {
                    Ok((entry, steps, kept)) => {
                        found = Some((piece.path, entry, steps, kept));
                        break;
                    }
                    Err(reached) => {
                        spent = spent.saturating_add(reached.saturating_sub(node.start_byte));
                    }
                }
            }
            // A failed attempt usually needs much more context. Growing the
            // stride keeps the number of attempts small in a deep tree.
            depth = depth.saturating_sub(stride);
            stride *= 2;
        }
        let Some((path, entry, steps, kept_nodes)) = found else {
            return Err(Box::new(root));
        };
        let Some(piece) = entry.subtree else {
            return Err(Box::new(root));
        };
        replace_piece(root, &path, piece, &steps, kept_nodes, change, language)
    }

    /// Parse one piece. On failure, returns the position it reached.
    fn try_piece(
        &mut self,
        language: &'static TSLanguage,
        source: &[u8],
        root: &ParsedNode,
        piece: &Piece<'_>,
        change: &Change,
        timeout: &ParseTimeout,
    ) -> Result<(StackEntry, Vec<Step>, usize), usize> {
        let old_resume = piece.node.end_byte.saturating_add(piece.reuse.gap as usize);
        self.discard_stack_iteratively();
        self.stack.push(StackEntry::base(
            piece.reuse.before,
            piece.node.start_byte,
            piece.node.start_point,
        ));
        let goal = Goal {
            state: piece.reuse.after,
            position: change.moved(old_resume),
        };
        if let Some(lexer) = &mut self.lexer {
            let start = piece.node.start_byte;
            lexer.adjacency.restart(start, piece.reuse.separated);
        }
        let mut cursor = Cursor::new(piece.node, *change);
        let run = self.run(language, source, Some(&goal), Some(&mut cursor), timeout);
        let Some(entry) = run.piece else {
            return Err(run.reached);
        };
        if fits(root, piece, &entry, change) {
            Ok((entry, cursor.steps, cursor.kept_nodes))
        } else {
            // The rejected node can be deep, so let the parser release it.
            self.stack.push(entry);
            Err(run.reached)
        }
    }

    /// Build the public tree from a finished run.
    fn finish(
        &mut self,
        run: super::Run,
        mut kept: Vec<Option<ParsedNode>>,
        language: &'static TSLanguage,
        context: LexContext,
    ) -> super::ParseResult {
        let trusted = run.trusted;
        let clean = run.errors.is_empty();
        let blanks = run.leading_blanks(language).iter();
        let lead = blanks.fold(0, |lead, blank| {
            lead.max(match blank.reuse.as_deref() {
                Some(reuse) if reuse.ahead != u32::MAX => {
                    blank.end_byte.saturating_add(reuse.ahead as usize)
                }
                _ => usize::MAX,
            })
        });
        let mut result = run.into_result(language, &mut kept);
        if let Some(root) = result.root.as_mut() {
            if trusted {
                self.mark_whole(root, language, context, clean, lead);
            } else {
                forget(root);
            }
        }
        result
    }

    fn mark_whole(
        &mut self,
        root: &mut ParsedNode,
        language: &'static TSLanguage,
        context: LexContext,
        clean: bool,
        lead: usize,
    ) {
        let Some(lexer) = self.lexer.take() else {
            return;
        };
        let whole = Rc::new(WholeParse {
            language,
            context,
            input: lexer.input,
            clean,
            lead,
        });
        root.reuse
            .get_or_insert_with(|| Box::new(NodeReuse::new(NEVER, NEVER)))
            .whole = Some(whole);
    }
}

/// Drop what a parse recorded when a broken table makes it unreliable.
fn forget(root: &mut ParsedNode) {
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        node.reuse = None;
        pending.extend(node.children.iter_mut());
    }
}

fn replace_piece(
    mut root: ParsedNode,
    path: &[usize],
    piece: Subtree,
    steps: &[Step],
    kept_nodes: usize,
    change: &Change,
    language: &'static TSLanguage,
) -> Result<(ParsedNode, ReuseSummary), Box<ParsedNode>> {
    let settled = piece.reuse.as_ref().map_or(usize::MAX, |reuse| {
        if reuse.ahead == u32::MAX {
            usize::MAX
        } else {
            piece.end_byte.saturating_add(reuse.ahead as usize)
        }
    });
    let count = |node: &ParsedNode| node.reuse.as_ref().map_or(0, |reuse| reuse.nodes);
    let new_nodes = piece.reuse.as_ref().map_or(0, |reuse| reuse.nodes);
    let mut replaced = &root;
    for &index in path {
        let Some(child) = replaced.children.get(index) else {
            return Err(Box::new(root));
        };
        replaced = child;
    }
    let old_nodes = count(replaced);
    let kept_around = count(&root).saturating_sub(old_nodes) as usize;

    let mut target = &mut root;
    for &index in path {
        // Every ancestor contains the edit, so only its end moves.
        target.end_point = change.moved_point(target.end_byte, target.end_point);
        target.end_byte = change.moved(target.end_byte);
        let end = target.end_byte;
        if let Some(reuse) = target.reuse.as_deref_mut() {
            reuse.ahead = reuse.ahead.max(NodeReuse::ahead_of(end, settled));
            reuse.nodes = reuse.nodes.saturating_sub(old_nodes) + new_nodes;
        }
        let mut children = target.children.iter_mut().skip(index);
        let Some(child) = children.next() else {
            // The path was checked above. Reuse nothing from a tree that is
            // only partly moved.
            forget(&mut root);
            return Err(Box::new(root));
        };
        for later in children {
            change.move_subtree(later);
        }
        target = child;
    }
    let old = std::mem::replace(target, ParsedNode::builder(0, Vec::new(), 0, 0).build());
    let own = old.reuse.as_ref().map(|r| (r.field_id, r.display_alias));
    let (field_id, display_alias) = (old.field_id, old.display_alias);
    let mut kept = replay(old, steps, change);
    let mut node = subtree_to_node_with(piece, Some(language as *const _), &mut kept);
    if let Some((own_field, own_alias)) = own {
        if field_id != own_field {
            node.field_id = field_id;
        }
        if display_alias != own_alias {
            node.display_alias = display_alias;
        }
    }
    *target = node;
    let summary = ReuseSummary {
        reused_nodes: kept_around + kept_nodes,
    };
    Ok((root, summary))
}
