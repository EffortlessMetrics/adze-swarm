//! Type definitions for the pure-Rust parser.
//!
//! These types are used internally by the parser and externally by callers
//! that receive [`ParseResult`].

use super::reuse::NodeReuse;
use super::{Point, TSLanguage, TSStateId, TSSymbol};
use crate::external_scanner::generated::{LanguageScanner, ScannedToken};
use crate::lex::native_callback::InvalidToken;

/// Stack entry for LR parsing
#[derive(Debug)]
pub(super) struct StackEntry {
    pub(super) state: TSStateId,
    pub(super) subtree: Option<Subtree>,
    #[allow(dead_code)]
    pub(super) position: usize,
    pub(super) point: Point,
    /// Non-RHS nodes encountered after this semantic stack entry.
    pub(super) pending: Pending,
    /// One past the last byte that decided this entry and what was skipped
    /// after it. `usize::MAX` when the lexer did not say.
    pub(super) settled: usize,
    /// An error was recorded here, so a later parse must meet it again.
    pub(super) dirty: bool,
}

/// Skipped nodes after a stack entry. There is rarely more than one.
pub(super) type Pending = smallvec::SmallVec<[Subtree; 1]>;

impl StackEntry {
    /// The state a parse starts from.
    pub(super) fn base(state: TSStateId, position: usize, point: Point) -> Self {
        Self {
            state,
            subtree: None,
            position,
            point,
            pending: Pending::new(),
            settled: 0,
            dirty: false,
        }
    }
}

/// Lexer state
#[derive(Debug)]
pub(super) struct Lexer {
    pub(super) input: Vec<u8>,
    pub(super) context: crate::lex::native_callback::LexContext,
    pub(super) adjacency: crate::lex::native_callback::Adjacency,
    #[allow(dead_code)]
    pub(super) position: usize,
    pub(super) external: Option<ExternalState>,
}

/// The external scanner of one parse.
#[derive(Debug)]
pub(super) struct ExternalState {
    pub(super) scanner: LanguageScanner<'static>,
    /// State after the last external token on the stack. `None` when the
    /// scanner has no hooks to save it, so every scan shares one instance.
    pub(super) committed: Option<Vec<u8>>,
    /// The state before the first scan is too large to save.
    pub(super) oversized: bool,
    /// State to commit if the current token is shifted.
    pub(super) pending: Option<Vec<u8>>,
    /// Where the last skipped separator ended. The scanner declined the
    /// position in front of it and is not asked again there.
    pub(super) declined: Option<usize>,
    /// The slots that a state asks for once the lexer has found nothing, as far
    /// as known. They follow a token that can match nothing, so the lex mode
    /// does not mark them. By state. Empty if there are none.
    pub(super) later: Vec<Option<Vec<bool>>>,
}

impl ExternalState {
    /// Scan from the committed state. `valid` has one entry per slot.
    ///
    /// A token in a slot that the parser cannot use is no token.
    pub(super) fn scan(
        &mut self,
        source: &[u8],
        position: usize,
        valid: &[bool],
    ) -> Result<Option<ScannedToken>, InvalidToken> {
        if self.oversized {
            return Err(InvalidToken::ScannerState);
        }
        self.pending = None;
        if let Some(state) = &self.committed {
            self.scanner
                .restore(state)
                .map_err(|_| InvalidToken::ScannerState)?;
        }
        let Some(token) = self
            .scanner
            .scan(source, position, valid)
            .filter(|token| valid.get(token.slot) == Some(&true))
        else {
            return Ok(None);
        };
        if self.committed.is_some() {
            self.pending = Some(
                self.scanner
                    .save()
                    .map_err(|_| InvalidToken::ScannerState)?,
            );
        }
        Ok(Some(token))
    }

    /// Scan with every slot valid. Tree-sitter asks like this once more when
    /// neither the scanner nor the lexer has found a token. Some scanners only
    /// then give one that the parser can use.
    pub(super) fn scan_any(&mut self, source: &[u8], position: usize) -> Option<super::Token> {
        let slots = self.scanner.language().external_token_count as usize;
        let token = self.scan(source, position, &vec![true; slots]).ok()??;
        if !self.scanner.is_unread(source, position..token.end) {
            return None;
        }
        let text = std::str::from_utf8(source).ok()?;
        text.get(token.start..token.end)?;
        Some(super::Token {
            symbol: self.scanner.column(token.slot),
            length: token.end - position,
            padding: token.start.checked_sub(position)?,
            is_extra: false,
            is_invalid: false,
            is_external: true,
            settled: usize::MAX,
        })
    }

    /// Scan for the slots in [`ExternalState::later`].
    pub(super) fn scan_later(
        &mut self,
        source: &[u8],
        position: usize,
        state: u16,
    ) -> Result<Option<ScannedToken>, InvalidToken> {
        let later = self.later.get(usize::from(state)).and_then(Option::as_ref);
        let later = later.filter(|later| !later.is_empty());
        match later.filter(|_| self.declined != Some(position)).cloned() {
            Some(later) => self.scan(source, position, &later),
            None => Ok(None),
        }
    }
}

/// Where the children of a [`Subtree`] lie in its [`Nodes`], side by side.
/// A parse with more nodes than this can count would take 270 GB for them.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Children {
    first: u32,
    count: u32,
}

impl Children {
    pub(crate) const NONE: Self = Self { first: 0, count: 0 };

    pub(crate) fn is_empty(self) -> bool {
        self.count == 0
    }

    pub(crate) fn places(self) -> std::ops::Range<usize> {
        let first = self.first as usize;
        first..first + self.count as usize
    }
}

/// Every node of a parse that has a parent. Nodes that the parser gives up
/// stay here until the next parse.
#[derive(Debug, Default)]
pub(crate) struct Nodes(Vec<Subtree>);

impl Nodes {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    #[cfg(feature = "pure-rust")]
    pub(crate) fn all(&self) -> &[Subtree] {
        &self.0
    }

    pub(super) fn children(&self, children: Children) -> &[Subtree] {
        self.0.get(children.places()).unwrap_or_default()
    }

    /// Store the children of one node.
    pub(super) fn add(&mut self, children: impl IntoIterator<Item = Subtree>) -> Children {
        let first = self.0.len();
        self.0.extend(children);
        let short = |place| u32::try_from(place).unwrap_or(u32::MAX);
        Children {
            first: short(first),
            count: short(self.0.len() - first),
        }
    }

    /// Add `after` behind the children of `node`.
    pub(super) fn extend(&mut self, node: &mut Subtree, after: impl IntoIterator<Item = Subtree>) {
        let mut children: Vec<_> = (node.children.places())
            .filter_map(|place| self.take(place))
            .collect();
        children.extend(after);
        node.children = self.add(children);
    }

    /// The node at `place`, which nothing else reads afterwards.
    pub(crate) fn take(&mut self, place: usize) -> Option<Subtree> {
        self.0.get_mut(place).map(|node| Subtree {
            reuse: node.reuse.take(),
            ..*node
        })
    }
}

/// Internal node representation during parsing
#[derive(Debug)]
pub(crate) struct Subtree {
    pub(crate) symbol: TSSymbol,
    pub(crate) children: Children,
    pub(crate) start_byte: usize,
    pub(crate) end_byte: usize,
    pub(crate) start_point: Point,
    pub(crate) end_point: Point,
    pub(crate) is_extra: bool,
    pub(crate) is_error: bool,
    pub(crate) is_missing: bool,
    /// Nonzero alias column on the selected incoming semantic edge.
    pub(crate) display_alias: Option<std::num::NonZeroU16>,
    /// Optional field identifier for this node within its parent
    pub(crate) field_id: Option<u16>,
    /// The outermost hidden rule that this node replaced as its only child,
    /// until a parent takes the node.
    pub(crate) promoted_from: Option<TSSymbol>,
    /// What a later parse needs to keep this node. Recorded on request.
    pub(crate) reuse: Option<Box<NodeReuse>>,
}

impl Subtree {
    /// Bring the node of a hidden rule back around the only child that had
    /// replaced it. Returns whether there was one.
    pub(crate) fn restore_hidden(&mut self, nodes: &mut Nodes) -> bool {
        let Some(symbol) = self.promoted_from.take() else {
            return false;
        };
        let wrapper = Self {
            symbol,
            children: Children::NONE,
            start_byte: self.start_byte,
            end_byte: self.end_byte,
            start_point: self.start_point,
            end_point: self.end_point,
            is_extra: false,
            is_error: false,
            is_missing: false,
            display_alias: None,
            field_id: None,
            promoted_from: None,
            // A later parse takes the child and wraps it again.
            reuse: None,
        };
        let only = std::mem::replace(self, wrapper);
        self.children = nodes.add([only]);
        true
    }
}

/// The result of a parse operation.
///
/// On success, `root` contains the root [`ParsedNode`] of the concrete syntax
/// tree and `errors` is empty. On failure, `root` may be `None` and `errors`
/// will contain one or more [`ParseError`]s.
pub struct ParseResult {
    /// Root node of the parse tree, or `None` if parsing failed completely.
    pub root: Option<ParsedNode>,
    /// Errors encountered during parsing.
    pub errors: Vec<ParseError>,
}

/// A node in the concrete syntax tree produced by the parser.
///
/// Each node records its symbol, byte range, child nodes, and various
/// classification flags. Use the accessor methods (e.g., [`kind`](Self::kind),
/// [`children`](Self::children), [`utf8_text`](Self::utf8_text)) rather than
/// accessing fields directly.
///
/// Cloning, dropping, and [`has_error`](Self::has_error) traverse iteratively.
/// Because this Unstable native type implements `Drop`, take owned children
/// with `std::mem::take(&mut node.children)` instead of moving the field out.
#[derive(Debug)]
pub struct ParsedNode {
    /// Numeric symbol identifier from the grammar.
    pub symbol: TSSymbol,
    /// Ordered child nodes.
    pub children: Vec<ParsedNode>,
    /// Inclusive start byte offset in the source.
    pub start_byte: usize,
    /// Exclusive end byte offset in the source.
    pub end_byte: usize,
    /// Start position as row/column.
    pub start_point: Point,
    /// End position as row/column.
    pub end_point: Point,
    /// Whether this node represents an "extra" token (e.g., whitespace or comment).
    pub is_extra: bool,
    /// Whether this node represents a parse error.
    pub is_error: bool,
    /// Whether the parser inserted this node to represent a missing token.
    pub is_missing: bool,
    /// Whether this is a named (as opposed to anonymous) grammar symbol.
    pub is_named: bool,
    /// Optional field identifier for this node within its parent.
    pub field_id: Option<u16>,
    // Display only. Extraction keeps using the original grammar symbol.
    pub(crate) display_alias: Option<std::num::NonZeroU16>,
    pub(crate) language: Option<*const TSLanguage>,
    /// What a later parse needs to keep this node, when recorded.
    pub(crate) reuse: Option<Box<NodeReuse>>,
}

impl Clone for ParsedNode {
    fn clone(&self) -> Self {
        // Each frame builds the same ordered children as the derived clone,
        // without using the call stack for a long reduction chain.
        let mut frames = vec![(self, Vec::with_capacity(self.children.len()))];
        loop {
            let (node, child_index) = {
                let (node, children) = frames.last().expect("root frame exists");
                (*node, children.len())
            };
            if let Some(child) = node.children.get(child_index) {
                frames.push((child, Vec::with_capacity(child.children.len())));
                continue;
            }
            let (node, children) = frames.pop().expect("completed frame exists");
            let cloned = Self {
                symbol: node.symbol,
                children,
                start_byte: node.start_byte,
                end_byte: node.end_byte,
                start_point: node.start_point,
                end_point: node.end_point,
                is_extra: node.is_extra,
                is_error: node.is_error,
                is_missing: node.is_missing,
                is_named: node.is_named,
                field_id: node.field_id,
                display_alias: node.display_alias,
                language: node.language,
                reuse: node.reuse.clone(),
            };
            if let Some((_, siblings)) = frames.last_mut() {
                siblings.push(cloned);
            } else {
                return cloned;
            }
        }
    }
}

impl Drop for ParsedNode {
    fn drop(&mut self) {
        let mut pending = std::mem::take(&mut self.children);
        while let Some(mut node) = pending.pop() {
            pending.append(&mut node.children);
            // `node` now owns no descendants, so its drop has constant depth.
        }
    }
}

impl ParsedNode {
    /// Extend this node around its actual ordered attachments.
    pub(super) fn include_child_bounds(&mut self) {
        for child in &self.children {
            if child.start_byte < self.start_byte {
                self.start_byte = child.start_byte;
                self.start_point = child.start_point;
            }
            if child.end_byte > self.end_byte {
                self.end_byte = child.end_byte;
                self.end_point = child.end_point;
            }
        }
    }
}

/// Builder for constructing [`ParsedNode`] values outside the parser.
///
/// Parser internals usually create nodes while reducing parse-table actions,
/// but tests and adapters often need to assemble small synthetic trees. The
/// builder centralizes the default node metadata so those callers do not need
/// to duplicate struct literals or reach into crate-private fields.
#[derive(Debug, Clone)]
pub struct ParsedNodeBuilder {
    symbol: TSSymbol,
    children: Vec<ParsedNode>,
    start_byte: usize,
    end_byte: usize,
    start_point: Point,
    end_point: Point,
    is_extra: bool,
    is_error: bool,
    is_missing: bool,
    is_named: bool,
    field_id: Option<u16>,
}

impl ParsedNodeBuilder {
    /// Creates a builder with byte-range-derived points and standard node flags.
    pub fn new(
        symbol: TSSymbol,
        children: Vec<ParsedNode>,
        start_byte: usize,
        end_byte: usize,
    ) -> Self {
        Self {
            symbol,
            children,
            start_byte,
            end_byte,
            start_point: Point {
                row: 0,
                column: start_byte as u32,
            },
            end_point: Point {
                row: 0,
                column: end_byte as u32,
            },
            is_extra: false,
            is_error: false,
            is_missing: false,
            is_named: true,
            field_id: None,
        }
    }

    /// Overrides the start point.
    pub fn start_point(mut self, point: Point) -> Self {
        self.start_point = point;
        self
    }

    /// Overrides the end point.
    pub fn end_point(mut self, point: Point) -> Self {
        self.end_point = point;
        self
    }

    /// Marks whether this node is an extra token.
    pub fn is_extra(mut self, is_extra: bool) -> Self {
        self.is_extra = is_extra;
        self
    }

    /// Marks whether this node is an error node.
    pub fn is_error(mut self, is_error: bool) -> Self {
        self.is_error = is_error;
        self
    }

    /// Marks whether this node was inserted as missing.
    pub fn is_missing(mut self, is_missing: bool) -> Self {
        self.is_missing = is_missing;
        self
    }

    /// Marks whether this node is named.
    pub fn is_named(mut self, is_named: bool) -> Self {
        self.is_named = is_named;
        self
    }

    /// Sets the optional field identifier for this node.
    pub fn field_id(mut self, field_id: Option<u16>) -> Self {
        self.field_id = field_id;
        self
    }

    /// Builds the parsed node with no associated language pointer.
    pub fn build(self) -> ParsedNode {
        ParsedNode {
            symbol: self.symbol,
            children: self.children,
            start_byte: self.start_byte,
            end_byte: self.end_byte,
            start_point: self.start_point,
            end_point: self.end_point,
            is_extra: self.is_extra,
            is_error: self.is_error,
            is_missing: self.is_missing,
            is_named: self.is_named,
            field_id: self.field_id,
            display_alias: None,
            language: None,
            reuse: None,
        }
    }
}

/// A parse error at a specific position in the source.
#[derive(Debug, Clone)]
pub struct ParseError {
    /// Explicit parser-work refusal, when this is not an input-token error.
    ///
    /// The outer position/point are the bounded checkpoint. `expected` and
    /// `found` do not describe an unexpected token when this field is `Some`.
    /// `None` preserves the older native error classification; it is not a
    /// promise that every other infrastructure failure has been classified.
    pub work_limit: Option<crate::errors::ParserWorkLimit>,
    /// Byte offset where the error occurred.
    pub position: usize,
    /// Row/column position of the error.
    pub point: Point,
    /// Symbol IDs that the parser expected at this position.
    pub expected: Vec<TSSymbol>,
    /// Symbol ID that the parser actually found.
    pub found: TSSymbol,
}
