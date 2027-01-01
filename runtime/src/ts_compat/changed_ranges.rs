//! The ranges where two trees differ, found as Tree-sitter finds them.
//!
//! Two walkers pass through the trees at the same time. Where the shown nodes
//! at one place differ, that place has changed. Hidden rules decide how far a
//! walker goes at a time, so this reads the document's whole tree and not the
//! one that `ts_compat` shows.

use super::{InputEdit, Point, Range, Tree, core_point};
use crate::document::{DocumentPoint, NodeId, SyntaxTree};
use crate::pure_parser;
use std::collections::HashMap;

/// A distance or a position in a text.
///
/// An edit can hold any numbers, so sums stop at the largest one.
#[derive(Clone, Copy, Default)]
struct Length {
    bytes: usize,
    row: u32,
    column: u32,
}

impl Length {
    fn new(bytes: usize, point: DocumentPoint) -> Self {
        Self {
            bytes,
            row: point.row,
            column: point.column,
        }
    }

    fn of_edit(bytes: usize, point: Point) -> Self {
        let pure_parser::Point { row, column } = core_point(point);
        Self { bytes, row, column }
    }

    fn point(self) -> Point {
        DocumentPoint {
            row: self.row,
            column: self.column,
        }
        .into()
    }

    fn plus(self, other: Self) -> Self {
        Self {
            bytes: self.bytes.saturating_add(other.bytes),
            row: self.row.saturating_add(other.row),
            column: match other.row {
                0 => self.column.saturating_add(other.column),
                _ => other.column,
            },
        }
    }

    /// The distance from `other` to `self`, or nothing if `self` is not behind.
    fn minus(self, other: Self) -> Self {
        if self.bytes <= other.bytes {
            return Self::default();
        }
        Self {
            bytes: self.bytes - other.bytes,
            row: self.row.saturating_sub(other.row),
            column: match self.row > other.row {
                true => self.column,
                false => self.column.saturating_sub(other.column),
            },
        }
    }

    fn min(self, other: Self) -> Self {
        if self.bytes < other.bytes {
            self
        } else {
            other
        }
    }

    fn max(self, other: Self) -> Self {
        if self.bytes > other.bytes {
            self
        } else {
            other
        }
    }
}

/// The space in front of a node, and the node's own text.
#[derive(Clone, Copy, Default)]
struct Extent {
    padding: Length,
    size: Length,
}

impl Extent {
    fn total(self) -> Length {
        self.padding.plus(self.size)
    }
}

/// Where a node stands. The space in front of it starts at `space`.
#[derive(Clone, Copy, Default)]
struct Place {
    space: Length,
    start: Length,
    end: Length,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Part {
    /// A node that Tree-sitter shows, by its own name or by an alias.
    Shown,
    Hidden,
    /// Skipped space, which Tree-sitter keeps in no node.
    Space,
}

struct Shape<'a> {
    syntax: &'a SyntaxTree,
    parts: Vec<Part>,
}

impl<'a> Shape<'a> {
    fn new(tree: &'a Tree) -> Self {
        let syntax = tree.document.syntax();
        let language = tree.document.language();
        let mut shows = HashMap::new();
        let parts = (0..syntax.node_count())
            .map(NodeId::new)
            .map(|id| {
                let Some(record) = syntax.node_record(id) else {
                    return Part::Hidden;
                };
                let (kind, flags) = (record.grammar_id(), record.flags());
                if id == syntax.root_id()
                    || record.alias_symbol_id().is_some()
                    || flags.is_error()
                    || *shows.entry(kind).or_insert_with(|| {
                        language
                            .display_kind(kind, None)
                            .is_none_or(|kind| kind.is_visible())
                    })
                {
                    Part::Shown
                } else if flags.is_extra() && !flags.is_missing() && record.edge_range().is_empty()
                {
                    Part::Space
                } else {
                    Part::Hidden
                }
            })
            .collect();
        Self { syntax, parts }
    }

    /// The end of the input. In Tree-sitter it is the last child of the root,
    /// with the space behind the last token in front of it.
    fn end_of_input(&self) -> NodeId {
        NodeId::new(self.syntax.node_count())
    }

    fn is_visible(&self, id: NodeId) -> bool {
        self.parts.get(id.as_usize()) == Some(&Part::Shown)
    }

    fn is_space(&self, id: NodeId) -> bool {
        self.parts.get(id.as_usize()) == Some(&Part::Space)
    }

    fn child_count(&self, parent: NodeId) -> usize {
        self.syntax
            .node_record(parent)
            .map_or(0, |record| record.edge_range().len())
    }

    /// The children from `index` on.
    fn all_children(&self, parent: NodeId, index: usize) -> impl Iterator<Item = NodeId> + '_ {
        (index..self.child_count(parent))
            .filter_map(move |index| self.syntax.child_id(parent, index))
            .chain((parent == self.syntax.root_id()).then(|| self.end_of_input()))
    }

    /// The children from `index` on, without skipped space.
    fn children(&self, parent: NodeId, index: usize) -> impl Iterator<Item = NodeId> + '_ {
        self.all_children(parent, index)
            .filter(move |child| !self.is_space(*child))
    }

    /// The extent of each node. Skipped space has none.
    fn extents(&self) -> Vec<Extent> {
        let mut extents = vec![Extent::default(); self.syntax.node_count() + 1];
        // Parents come before their children.
        let mut spaces = vec![Length::default(); extents.len()];
        for id in (0..extents.len()).map(NodeId::new) {
            let space = spaces.get(id.as_usize()).copied().unwrap_or_default();
            let mut at = space;
            if !self.is_space(id)
                && let Some(record) = self.syntax.node_record(id)
                && let Some(extent) = extents.get_mut(id.as_usize())
            {
                let (bytes, points) = (record.byte_range(), record.point_range());
                // Beside an error, a missing token can stand before the end of
                // the node in front of it.
                let start = Length::new(bytes.start, points.start).max(space);
                extent.padding = start.minus(space);
                extent.size = Length::new(bytes.end, points.end).minus(start);
            }
            for child in self.children(id, 0) {
                if let Some(space) = spaces.get_mut(child.as_usize()) {
                    *space = at;
                }
                if let Some(record) = self.syntax.node_record(child) {
                    at = Length::new(record.byte_range().end, record.point_range().end).max(at);
                }
            }
        }
        if let Some(root) = self.syntax.node_record(self.syntax.root_id())
            && let Some(space) = spaces.last()
            && let Some(last) = extents.last_mut()
        {
            let end = Length::new(root.byte_range().end, root.point_range().end);
            last.padding = end.minus(*space);
        }
        extents
    }

    /// Move the nodes as an edit moves them in Tree-sitter.
    fn edit(&self, extents: &mut [Extent], edit: &InputEdit) {
        let mut stack = vec![(
            self.syntax.root_id(),
            Length::of_edit(edit.start_byte, edit.start_position),
            Length::of_edit(edit.old_end_byte, edit.old_end_position),
            Length::of_edit(edit.new_end_byte, edit.new_end_position),
        )];
        while let Some((id, start, old_end, mut new_end)) = stack.pop() {
            let Some(extent) = extents.get_mut(id.as_usize()) else {
                continue;
            };
            let inserts = old_end.bytes == start.bytes;
            let does_nothing = inserts && new_end.bytes == start.bytes;
            let (padding, size, total) = (extent.padding, extent.size, extent.total());
            if start.bytes > total.bytes || (does_nothing && start.bytes == total.bytes) {
                continue;
            }
            if old_end.bytes <= padding.bytes {
                extent.padding = new_end.plus(padding.minus(old_end));
            } else if start.bytes < padding.bytes {
                extent.size = size.minus(old_end.minus(padding));
                extent.padding = new_end;
            } else if start.bytes < total.bytes || inserts {
                extent.size = new_end.minus(padding).plus(total.minus(old_end));
            }

            let mut right = Length::default();
            for (index, child) in self.children(id, 0).enumerate() {
                let total = extents
                    .get(child.as_usize())
                    .map_or_else(Length::default, |extent| extent.total());
                let left = right;
                right = left.plus(total);
                if right.bytes < start.bytes {
                    continue;
                }
                if left.bytes > old_end.bytes
                    || (left.bytes == old_end.bytes && total.bytes > 0 && index > 0)
                {
                    break;
                }
                let child_start = start.minus(left);
                // The first node that touches the edit takes all new text.
                // The ones behind it only lose text, and the ones before keep it.
                if right.bytes > start.bytes || inserts {
                    stack.push((child, child_start, old_end.minus(left), new_end.minus(left)));
                    new_end = start;
                }
            }
        }
    }

    fn places(&self, extents: &[Extent]) -> Vec<Place> {
        let mut places = vec![Place::default(); extents.len()];
        let place = |space: Length, id: NodeId| {
            let extent = extents.get(id.as_usize()).copied().unwrap_or_default();
            let start = space.plus(extent.padding);
            Place {
                space,
                start,
                end: start.plus(extent.size),
            }
        };
        let root = self.syntax.root_id();
        if let Some(own) = places.get_mut(root.as_usize()) {
            *own = place(Length::default(), root);
        }
        for id in (0..extents.len()).map(NodeId::new) {
            let mut at = places.get(id.as_usize()).copied().unwrap_or_default().space;
            // Skipped space gets an empty place here, so that the ends of the
            // children go up and `child_behind` can search them.
            for child in self.all_children(id, 0) {
                let found = place(at, child);
                at = found.end;
                if let Some(own) = places.get_mut(child.as_usize()) {
                    *own = found;
                }
            }
        }
        places
    }
}

#[derive(Clone, Copy)]
struct Step {
    id: NodeId,
    is_first_child: bool,
    /// The closest shown node above. Lists can nest hidden rules very deeply.
    shown_above: Option<NodeId>,
}

/// A walk over the shown nodes and the spaces in front of them.
struct Walker<'a> {
    shape: Shape<'a>,
    places: Vec<Place>,
    /// The nodes from the root down.
    stack: Vec<Step>,
    /// How many shown nodes the walker stands in.
    depth: usize,
    /// Whether it stands in the space in front of the last node.
    in_space: bool,
}

impl<'a> Walker<'a> {
    fn new(tree: &'a Tree) -> Self {
        let shape = Shape::new(tree);
        let mut extents = shape.extents();
        if !tree.document.moves_nodes() {
            for edit in &tree.edits {
                shape.edit(&mut extents, edit);
            }
        }
        Self {
            places: shape.places(&extents),
            stack: vec![Step {
                id: shape.syntax.root_id(),
                is_first_child: true,
                shown_above: None,
            }],
            shape,
            depth: 1,
            in_space: false,
        }
    }

    fn is_done(&self) -> bool {
        self.stack.is_empty()
    }

    fn place(&self, id: NodeId) -> Place {
        self.places.get(id.as_usize()).copied().unwrap_or_default()
    }

    fn top(&self) -> Option<(NodeId, Place)> {
        self.stack.last().map(|step| (step.id, self.place(step.id)))
    }

    fn start(&self) -> Length {
        self.top().map_or_else(Length::default, |(_, place)| {
            if self.in_space {
                place.space
            } else {
                place.start
            }
        })
    }

    fn end(&self) -> Length {
        self.top().map_or_else(Length::default, |(_, place)| {
            if self.in_space {
                place.start
            } else {
                place.end
            }
        })
    }

    fn push(&mut self, id: NodeId, is_first_child: bool) {
        let above = self.stack.last().and_then(|step| {
            let is_visible = self.shape.is_visible(step.id);
            is_visible.then_some(step.id).or(step.shown_above)
        });
        self.stack.push(Step {
            id,
            is_first_child,
            shown_above: above,
        });
    }

    fn top_is_visible(&self) -> bool {
        self.top().is_some_and(|(id, _)| self.shape.is_visible(id))
    }

    /// What is shown here: the kind and the name that an alias gives.
    fn shown(&self) -> Option<(adze_ir::SymbolId, Option<adze_ir::SymbolId>)> {
        let step = self.stack.last()?;
        let id = match self.shape.is_visible(step.id) && !self.in_space {
            true => step.id,
            false => step.shown_above?,
        };
        let record = self.shape.syntax.node_record(id)?;
        Some((record.grammar_id(), record.alias_symbol_id()))
    }

    /// Whether the walkers stand at different hidden tokens with text. Nothing
    /// shows these in Tree-sitter, but here they are nodes, such as a number
    /// and a name in a grammar from Rust types.
    fn tokens_differ(one: &Self, other: &Self) -> bool {
        let token = |walker: &Self| {
            let (id, place) = walker.top()?;
            let record = walker.shape.syntax.node_record(id)?;
            (!walker.shape.is_visible(id)
                && record.flags().is_terminal()
                && place.start.bytes < place.end.bytes)
                .then(|| record.grammar_id())
        };
        token(one)
            .zip(token(other))
            .is_some_and(|(one, other)| one != other)
    }

    fn ascend(&mut self) {
        if self.top_is_visible() && !self.in_space {
            self.depth = self.depth.saturating_sub(1);
        }
        if let Some(step) = self.stack.pop()
            && !step.is_first_child
        {
            self.in_space = false;
        }
    }

    /// Go down to the first shown node that ends behind `goal`.
    fn descend(&mut self, goal: usize) -> bool {
        if self.in_space {
            return false;
        }
        while let Some((parent, _)) = self.top() {
            let Some(child) = self.child_behind(parent, goal) else {
                return false;
            };
            let is_first = self.shape.children(parent, 0).next() == Some(child);
            self.push(child, is_first);
            if self.shape.is_visible(child) {
                if self.place(child).start.bytes > goal {
                    self.in_space = true;
                } else {
                    self.depth += 1;
                }
                return true;
            }
        }
        false
    }

    /// The first child that ends behind `goal`.
    fn child_behind(&self, parent: NodeId, goal: usize) -> Option<NodeId> {
        let (mut low, mut high) = (0, self.shape.child_count(parent));
        while low < high {
            let middle = low.midpoint(high);
            let child = self.shape.syntax.child_id(parent, middle)?;
            if self.place(child).end.bytes > goal {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        self.shape
            .children(parent, low)
            .find(|child| self.place(*child).end.bytes > goal)
    }

    fn advance(&mut self) {
        if self.in_space {
            self.in_space = false;
            if self.top_is_visible() {
                self.depth += 1;
            } else {
                self.descend(0);
            }
            return;
        }
        loop {
            if self.top_is_visible() {
                self.depth = self.depth.saturating_sub(1);
            }
            let Some(Step { id, .. }) = self.stack.pop() else {
                return;
            };
            if self.is_done() {
                return;
            }
            let next = self.shape.syntax.parent_edge_record(id).and_then(|edge| {
                self.shape
                    .children(edge.parent_id(), edge.child_index() + 1)
                    .next()
            });
            let Some(next) = next else {
                continue;
            };
            self.push(next, false);
            if !self.shape.is_visible(next) {
                self.descend(0);
            } else if self.place(next).start.bytes > self.place(next).space.bytes {
                self.in_space = true;
            } else {
                self.depth += 1;
            }
            return;
        }
    }

    fn pass(&mut self, position: Length) {
        while !self.is_done() && self.end().bytes <= position.bytes {
            self.advance();
        }
    }
}

fn add(ranges: &mut Vec<Range>, start: Length, end: Length) {
    if let Some(last) = ranges.last_mut()
        && start.bytes <= last.end_byte
    {
        last.end_byte = end.bytes;
        last.end_point = end.point();
    } else if start.bytes < end.bytes {
        ranges.push(Range {
            start_byte: start.bytes,
            end_byte: end.bytes,
            start_point: start.point(),
            end_point: end.point(),
        });
    }
}

/// Add the range between two positions, whichever comes first.
fn add_between(ranges: &mut Vec<Range>, one: Length, other: Length) {
    if one.bytes < other.bytes {
        add(ranges, one, other);
    } else if other.bytes < one.bytes {
        add(ranges, other, one);
    }
}

pub(super) fn changed_ranges(old: &Tree, new: &Tree) -> Vec<Range> {
    let mut ranges = Vec::new();
    let (mut old, mut new) = (Walker::new(old), Walker::new(new));
    let (old_size, new_size) = (old.end(), new.end());
    add_between(&mut ranges, old.start(), new.start());
    let mut position = old.start().max(new.start());

    while !old.is_done() && !new.is_done() {
        let mut next = position;
        let mut is_changed = old.shown() != new.shown();
        if is_changed {
            next = old.end().min(new.end());
        } else {
            match (old.descend(position.bytes), new.descend(position.bytes)) {
                (true, true) => {}
                (true, false) => {
                    is_changed = true;
                    next = old.end();
                }
                (false, true) => {
                    is_changed = true;
                    next = new.end();
                }
                (false, false) => {
                    is_changed = Walker::tokens_differ(&old, &new);
                    next = old.end().min(new.end());
                }
            }
        }

        old.pass(next);
        new.pass(next);
        while old.depth > new.depth && !old.is_done() {
            old.ascend();
        }
        while new.depth > old.depth && !new.is_done() {
            new.ascend();
        }
        if is_changed {
            add(&mut ranges, position, next);
        }
        position = next;
    }
    add_between(&mut ranges, old_size, new_size);
    ranges
}
