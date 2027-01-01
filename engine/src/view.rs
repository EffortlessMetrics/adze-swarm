//! Parse text and look at the tree from safe Rust.
//!
//! Tree-sitter's C interface shows only the nodes that have a name. Adze's
//! documents also show the rules that a grammar hides, so a [`Shape`] says
//! which nodes to leave out. Nothing here copies the tree: a [`Node`] is a
//! place in it, and a [`Cursor`] knows the way there.

use crate::abi::*;
use crate::generated::GeneratedLanguage;
use crate::language::Lang;
use crate::language_api::{field_name, symbol_name};
use crate::length::Length;
use crate::parser::{
    TSParser, ts_parser_delete, ts_parser_new, ts_parser_parse_string, ts_parser_set_language,
};
use crate::subtree::{Subtree, flag};
use std::collections::HashMap;
use std::ffi::CStr;
use std::ptr::{NonNull, null};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, PoisonError, RwLock};

mod mistakes;

pub use mistakes::{Found, Mistake};

/// The nodes that a caller sees. The children of the others take their place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    /// Every node, as the parser made it.
    Raw,
    /// All but the helpers of repetitions. How the parser nests these depends
    /// on its steps and not only on the text.
    Rules,
    /// Nodes with a name, and hidden tokens.
    Visible,
}

impl Shape {
    /// Whether to leave a node out with all that is in it. The token behind the
    /// text is nothing that a grammar has.
    #[inline]
    fn drops(self, tree: Subtree) -> bool {
        self != Self::Raw && tree.symbol() == SYM_END && tree.child_count() == 0
    }

    /// Whether the children of a node stand in its place.
    #[inline]
    fn opens(self, tree: Subtree, alias: TSSymbol) -> bool {
        let hidden = match self {
            Self::Raw => return false,
            Self::Rules => flag::VISIBLE | flag::NAMED,
            Self::Visible => flag::VISIBLE,
        };
        tree.flags() & hidden == 0 && alias == 0 && tree.child_count() > 0
    }
}

/// Lists longer than this are kept once somebody asks for a child by number.
const LONG: usize = 16;

/// How often searches can go through a whole tree, see
/// [`Tree::is_searched_through`]. The way to a node in a usual text is shorter.
const SEARCHES: usize = 64;

/// The name of a symbol, or nothing if the language has no such symbol.
#[must_use]
pub fn name_of(language: Lang, symbol: TSSymbol) -> &'static str {
    text(symbol_name(language, symbol))
}

/// The name of a field, or nothing if the language has no such field.
#[must_use]
pub fn name_of_field(language: Lang, field: TSFieldId) -> &'static str {
    if field == 0 || u32::from(field) > language.field_count() {
        return "";
    }
    text(field_name(language, field))
}

/// A finished parse. Copies share the nodes.
pub struct Tree {
    tree: TSTree,
    /// The children of nodes with many of them.
    lists: RwLock<HashMap<(usize, Shape), List>>,
    /// How many nodes searches for a parent have looked at.
    searched: AtomicUsize,
}

/// Where the children of one node are.
type List = Arc<[Place]>;

/// A [`Node`] of the same tree.
#[derive(Clone, Copy)]
struct Place {
    place: NonNull<Subtree>,
    start: Length,
    alias: TSSymbol,
    field: TSFieldId,
}

// SAFETY: the nodes below a tree never change, and the lock of their arena
// guards the counts of references, see `arena`. The language is constant.
unsafe impl Send for Tree {}
// SAFETY: as above.
unsafe impl Sync for Tree {}

impl std::fmt::Debug for Tree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tree")
    }
}

/// Parse a text. With the edited tree of an older text, only the parts that
/// changed are read again. `None` if the text is longer than `u32::MAX` bytes
/// or if the engine does not know the version of the language.
#[must_use]
pub fn parse(language: Lang, text: &str, old: Option<&Tree>) -> Option<Tree> {
    // SAFETY: the parser and the language are valid.
    let set = |parser: &mut TSParser| unsafe { ts_parser_set_language(parser, language.as_ptr()) };
    parse_with(set, text, old)
}

/// The same as [`parse`] for a language that Adze generated, which is faster.
#[must_use]
pub fn parse_generated(
    language: &'static GeneratedLanguage,
    text: &str,
    old: Option<&Tree>,
) -> Option<Tree> {
    parse_with(|parser| parser.set_generated_language(language), text, old)
}

fn parse_with(
    set_language: impl FnOnce(&mut TSParser) -> bool,
    text: &str,
    old: Option<&Tree>,
) -> Option<Tree> {
    let length = u32::try_from(text.len()).ok()?;
    let old = old.map_or(null(), |old| &raw const old.tree);
    // SAFETY: the parser lives until it is deleted here, and the language and
    // the old tree are valid. The text has `length` bytes.
    unsafe {
        let parser = ts_parser_new();
        let tree = if set_language(&mut *parser) {
            ts_parser_parse_string(parser, old, text.as_ptr().cast(), length)
        } else {
            std::ptr::null_mut()
        };
        ts_parser_delete(parser);
        NonNull::new(tree).map(|tree| Tree::new(*Box::from_raw(tree.as_ptr())))
    }
}

impl Tree {
    fn new(tree: TSTree) -> Self {
        Self {
            tree,
            lists: RwLock::default(),
            searched: AtomicUsize::new(0),
        }
    }

    /// The language of the tree.
    #[must_use]
    pub fn language(&self) -> Lang {
        self.tree.lang()
    }

    /// The tree as it has to be for a parse of the text after these edits. Each
    /// edit counts from the text that the ones before it left.
    #[must_use]
    pub fn edited(&self, edits: &[TSInputEdit]) -> Self {
        let mut tree = self.tree.copy();
        for edit in edits {
            tree.edit(edit);
        }
        Self::new(tree)
    }

    /// The root.
    #[must_use]
    pub fn root(&self) -> Node<'_> {
        Node {
            tree: self,
            place: &self.tree.root,
            start: self.tree.root.padding(),
            alias: 0,
            field: 0,
        }
    }

    /// Whether searches for parents and siblings have looked at far more nodes
    /// than the tree has. Then another way to them pays.
    #[must_use]
    pub fn is_searched_through(&self) -> bool {
        let nodes = self.tree.root.visible_descendant_count() as usize;
        self.searched.load(Relaxed) / SEARCHES > nodes + 1024
    }

    fn list<'t>(&'t self, node: Node<'t>, shape: Shape) -> List {
        let key = (node.id(), shape);
        let known = self.lists.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(list) = known.get(&key) {
            return list.clone();
        }
        drop(known);
        let list: List = node
            .children(shape)
            .map(|child| Place {
                place: NonNull::from(child.place),
                start: child.start,
                alias: child.alias,
                field: child.field,
            })
            .collect();
        let mut lists = self.lists.write().unwrap_or_else(PoisonError::into_inner);
        lists.entry(key).or_insert(list).clone()
    }
}

/// A node with its position and the names that its parent gives it.
#[derive(Clone, Copy)]
pub struct Node<'t> {
    tree: &'t Tree,
    place: &'t Subtree,
    start: Length,
    alias: TSSymbol,
    field: TSFieldId,
}

impl std::fmt::Debug for Node<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bytes = self.start_byte()..self.end_byte();
        write!(f, "Node({} {bytes:?})", self.kind())
    }
}

impl PartialEq for Node<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for Node<'_> {}

impl<'t> Node<'t> {
    /// A number that no other node of the same tree has.
    #[inline]
    #[must_use]
    pub fn id(self) -> usize {
        std::ptr::from_ref(self.place).addr()
    }

    /// The tree of the node.
    #[must_use]
    pub fn tree(self) -> &'t Tree {
        self.tree
    }

    /// The symbol without regard to an alias.
    #[inline]
    #[must_use]
    pub fn symbol(self) -> TSSymbol {
        self.place.symbol()
    }

    /// The symbol whose name the parent gives this node, or zero.
    #[inline]
    #[must_use]
    pub fn alias(self) -> TSSymbol {
        self.alias
    }

    /// The field of the node in its parent, or zero. If hidden nodes lie
    /// between the two, the innermost one that has a field decides.
    #[inline]
    #[must_use]
    pub fn field(self) -> TSFieldId {
        self.field
    }

    /// The name of [`Self::field`].
    #[must_use]
    pub fn field_name(self) -> Option<&'t str> {
        (self.field != 0).then(|| name_of_field(self.tree.language(), self.field))
    }

    /// The name that callers see.
    #[must_use]
    pub fn kind(self) -> &'t str {
        let symbol = if self.alias == 0 {
            self.symbol()
        } else {
            self.alias
        };
        name_of(self.tree.language(), symbol)
    }

    /// The first byte.
    #[inline]
    #[must_use]
    pub fn start_byte(self) -> usize {
        self.start.bytes as usize
    }

    /// The byte behind the last one.
    #[inline]
    #[must_use]
    pub fn end_byte(self) -> usize {
        self.end().bytes as usize
    }

    /// Row and column of the first byte.
    #[inline]
    #[must_use]
    pub fn start_point(self) -> TSPoint {
        self.start.extent
    }

    /// Row and column of the byte behind the last one.
    #[inline]
    #[must_use]
    pub fn end_point(self) -> TSPoint {
        self.end().extent
    }

    #[inline]
    fn end(self) -> Length {
        self.start.plus(self.place.size())
    }

    /// Whether callers of Tree-sitter see the node.
    #[inline]
    #[must_use]
    pub fn is_visible(self) -> bool {
        self.alias != 0 || self.place.is_visible()
    }

    /// Whether a rule or an alias in the grammar gives the node its name.
    #[must_use]
    pub fn is_named(self) -> bool {
        if self.alias == 0 {
            self.place.is_named()
        } else {
            self.tree.language().metadata(self.alias).named
        }
    }

    /// Whether the node can stand anywhere, such as a comment.
    #[inline]
    #[must_use]
    pub fn is_extra(self) -> bool {
        self.place.is_extra()
    }

    /// Whether the parser added a token that the text does not have.
    #[inline]
    #[must_use]
    pub fn is_missing(self) -> bool {
        self.place.is_missing()
    }

    /// Whether the node is text that does not fit the grammar.
    #[inline]
    #[must_use]
    pub fn is_error(self) -> bool {
        self.place.is_error()
    }

    /// Whether there is a mistake in the node.
    #[inline]
    #[must_use]
    pub fn has_error(self) -> bool {
        self.place.error_cost() > 0
    }

    /// Whether the node is a token.
    #[inline]
    #[must_use]
    pub fn is_token(self) -> bool {
        self.place.child_count() == 0
    }

    /// Whether the node is a helper of a repetition.
    #[must_use]
    pub fn is_repetition(self) -> bool {
        self.alias == 0 && self.place.is_repetition()
    }

    /// The children, in order.
    #[inline]
    #[must_use]
    pub fn children(self, shape: Shape) -> Children<'t> {
        Children {
            shape,
            level: Level::new(self, 0),
            outer: Vec::new(),
        }
    }

    /// Whether the children are not the ones that the parser gave the node.
    fn is_reshaped(self, shape: Shape) -> bool {
        (Level::new(self, 0))
            .any(|child| shape.drops(*child.place) || shape.opens(*child.place, child.alias))
    }

    /// How many children there are.
    #[must_use]
    pub fn child_count(self, shape: Shape) -> usize {
        if !self.is_reshaped(shape) {
            return self.place.child_count() as usize;
        }
        let few = self.children(shape).take(LONG + 1).count();
        if few <= LONG {
            return few;
        }
        self.tree.list(self, shape).len()
    }

    /// A child by its number.
    #[must_use]
    pub fn child(self, shape: Shape, index: usize) -> Option<Self> {
        if index < LONG {
            return self.children(shape).nth(index);
        }
        let list = self.tree.list(self, shape);
        list.get(index).map(|child| Self {
            tree: self.tree,
            // SAFETY: the list has places in this tree, which outlives 't.
            place: unsafe { child.place.as_ref() },
            start: child.start,
            alias: child.alias,
            field: child.field,
        })
    }

    /// The number of a child.
    #[must_use]
    pub fn index_of(self, shape: Shape, child: Self) -> Option<usize> {
        let index = self.children(shape).position(|other| other == child)?;
        self.tree.searched.fetch_add(index, Relaxed);
        Some(index)
    }

    /// The way from the root to this node.
    #[must_use]
    pub fn path(self, shape: Shape) -> Cursor<'t> {
        let root = self.tree.root();
        let mut path = Vec::new();
        let mut resume = Level::new(root, 0);
        let mut looked = 0;
        // A node has all nodes below it in its range. Two neighbours can both
        // touch an empty node, so the way can also be behind the second one.
        loop {
            if self == root {
                break;
            }
            let found = loop {
                let index = (resume.index, resume.structural);
                looked += 1;
                match resume.next() {
                    Some(child) if child.start.bytes > self.start.bytes => break None,
                    Some(child) if child == self => {
                        // The names depend on the shape.
                        path.push(Step::new(child, index.0, index.1));
                        self.tree.searched.fetch_add(looked, Relaxed);
                        return Cursor {
                            shape,
                            start: root,
                            path,
                        };
                    }
                    Some(child) if child.end().bytes >= self.end().bytes && !child.is_token() => {
                        break Some(Step::new(child, index.0, index.1));
                    }
                    Some(_) => {}
                    None => break None,
                }
            };
            if let Some(step) = found {
                resume = Level::new(step.node, step.node.label(shape));
                path.push(step);
            } else {
                let Some(step) = path.pop() else { break };
                let (parent, label) = match path.last() {
                    Some(parent) => (parent.node, parent.node.label(shape)),
                    None => (root, 0),
                };
                resume = Level::new(parent, label);
                // Steps lead back only for nodes without text.
                while resume.next().is_some_and(|child| child != step.node) {}
            }
        }
        path.clear();
        Cursor {
            shape,
            start: root,
            path,
        }
    }

    /// The field that the children take over if they stand in for this node.
    #[inline]
    fn label(self, shape: Shape) -> TSFieldId {
        if shape.opens(*self.place, self.alias) {
            self.field
        } else {
            0
        }
    }

    /// The node around this one.
    #[must_use]
    pub fn parent(self, shape: Shape) -> Option<Self> {
        let mut path = self.path(shape);
        path.goto_parent().then(|| path.node())
    }

    /// The node behind this one in the same parent.
    #[must_use]
    pub fn next_sibling(self, shape: Shape) -> Option<Self> {
        let mut path = self.path(shape);
        path.goto_next_sibling().then(|| path.node())
    }

    /// The node before this one in the same parent.
    #[must_use]
    pub fn prev_sibling(self, shape: Shape) -> Option<Self> {
        let mut path = self.path(shape);
        path.goto_prev_sibling().then(|| path.node())
    }

    /// A cursor that starts here and does not leave the node.
    #[must_use]
    pub fn walk(self, shape: Shape) -> Cursor<'t> {
        Cursor {
            shape,
            start: self,
            path: Vec::new(),
        }
    }
}

fn text<'a>(name: *const std::ffi::c_char) -> &'a str {
    if name.is_null() {
        return "";
    }
    // SAFETY: the names of a language are constant and end with a zero.
    let name: &'a CStr = unsafe { CStr::from_ptr(name) };
    name.to_str().unwrap_or_default()
}

/// The direct children of one node, whatever their shape.
#[derive(Clone)]
struct Level<'t> {
    tree: &'t Tree,
    list: &'t [Subtree],
    aliases: *const TSSymbol,
    fields: &'t [TSFieldMapEntry],
    /// The field of the parent, if this list stands in its place.
    outer: TSFieldId,
    /// Where the next child starts, with its padding, or the start of the
    /// parent for the first one.
    position: Length,
    index: u32,
    /// The same number without extras.
    structural: u32,
}

impl<'t> Level<'t> {
    #[inline]
    fn new(parent: Node<'t>, outer: TSFieldId) -> Self {
        let language = parent.tree.language();
        let production = parent.place.production_id();
        Self {
            tree: parent.tree,
            list: parent.place.children(),
            aliases: language.alias_sequence(production),
            // Production 0 has no names.
            fields: if production == 0 {
                &[]
            } else {
                language.field_map(production)
            },
            outer,
            position: parent.start,
            index: 0,
            structural: 0,
        }
    }
}

impl<'t> Iterator for Level<'t> {
    type Item = Node<'t>;

    #[inline]
    fn next(&mut self) -> Option<Node<'t>> {
        let place = self.list.get(self.index as usize)?;
        let start = if self.index == 0 {
            self.position
        } else {
            self.position.plus(place.padding())
        };
        let mut node = Node {
            tree: self.tree,
            place,
            start,
            alias: 0,
            field: 0,
        };
        if !place.is_extra() {
            if !self.aliases.is_null() {
                // SAFETY: a sequence has a place for each child that is no
                // extra.
                node.alias = unsafe { *self.aliases.add(self.structural as usize) };
            }
            let own = self
                .fields
                .iter()
                .find(|entry| !entry.inherited && u32::from(entry.child_index) == self.structural);
            node.field = own.map_or(self.outer, |entry| entry.field_id);
            self.structural += 1;
        }
        self.index += 1;
        self.position = start.plus(place.size());
        Some(node)
    }
}

/// The children of a node in some shape. See [`Node::children`].
#[derive(Clone)]
pub struct Children<'t> {
    shape: Shape,
    level: Level<'t>,
    /// The lists around the current one.
    outer: Vec<Level<'t>>,
}

impl<'t> Iterator for Children<'t> {
    type Item = Node<'t>;

    #[inline]
    fn next(&mut self) -> Option<Node<'t>> {
        loop {
            if let Some(node) = self.level.next() {
                if self.shape.drops(*node.place) {
                    continue;
                }
                if !self.shape.opens(*node.place, node.alias) {
                    return Some(node);
                }
                let inner = Level::new(node, node.field);
                self.outer.push(std::mem::replace(&mut self.level, inner));
            } else {
                self.level = self.outer.pop()?;
            }
        }
    }
}

/// A node on the way from the start of a cursor to the current one.
#[derive(Clone, Copy, Debug)]
struct Step<'t> {
    node: Node<'t>,
    index: u32,
    structural: u32,
}

impl<'t> Step<'t> {
    fn new(node: Node<'t>, index: u32, structural: u32) -> Self {
        Self {
            node,
            index,
            structural,
        }
    }
}

/// A node and the way to it. Going from node to node does not search.
#[derive(Clone, Debug)]
pub struct Cursor<'t> {
    shape: Shape,
    start: Node<'t>,
    /// The steps below the start, also the ones that the shape leaves out.
    path: Vec<Step<'t>>,
}

impl<'t> Cursor<'t> {
    /// The current node.
    #[must_use]
    pub fn node(&self) -> Node<'t> {
        self.path.last().map_or(self.start, |step| step.node)
    }

    /// The node where the cursor started.
    #[must_use]
    pub fn start(&self) -> Node<'t> {
        self.start
    }

    /// The node at this height. The start is at height 0.
    fn at(&self, height: usize) -> Node<'t> {
        (height.checked_sub(1))
            .and_then(|index| self.path.get(index))
            .map_or(self.start, |step| step.node)
    }

    /// Whether this is the node where the cursor started.
    #[must_use]
    pub fn is_at_start(&self) -> bool {
        self.path.is_empty()
    }

    /// Start again at another node.
    pub fn reset(&mut self, node: Node<'t>) {
        self.path.clear();
        self.start = node;
    }

    /// The children of the step at this height. The start of the cursor never
    /// passes its field on, because it is the parent of what it shows.
    fn level(&self, height: usize) -> Level<'t> {
        let node = self.at(height);
        let outer = if height == 0 {
            0
        } else {
            node.label(self.shape)
        };
        Level::new(node, outer)
    }

    /// Whether the children of the step at this height stand in its place.
    fn opens(&self, height: usize) -> bool {
        height > 0 && {
            let node = self.at(height);
            self.shape.opens(*node.place, node.alias)
        }
    }

    /// The height of the shown node around the current one.
    fn parent_height(&self) -> Option<usize> {
        let mut height = self.path.len().checked_sub(1)?;
        while self.opens(height) {
            height -= 1;
        }
        Some(height)
    }

    /// Go to the first or last child, whether shown or not.
    fn enter(&mut self, last: bool) -> bool {
        let mut level = self.level(self.path.len());
        let mut step = None;
        loop {
            let (index, structural) = (level.index, level.structural);
            let Some(node) = level.next() else { break };
            step = Some(Step::new(node, index, structural));
            if !last {
                break;
            }
        }
        self.path.extend(step);
        step.is_some()
    }

    /// Go to the node beside the current one, whether shown or not. It can be
    /// in another list, but is also below the step at the height `base`.
    fn pass(&mut self, base: usize, back: bool) -> bool {
        while self.path.len() > base
            && let Some(step) = self.path.pop()
        {
            let mut level = self.level(self.path.len());
            let mut beside = None;
            if back {
                while level.index < step.index {
                    let (index, structural) = (level.index, level.structural);
                    let Some(node) = level.next() else { break };
                    beside = Some(Step::new(node, index, structural));
                }
            } else {
                level.index = step.index + 1;
                level.structural = step.structural + u32::from(!step.node.is_extra());
                level.position = step.node.end();
                let (index, structural) = (level.index, level.structural);
                beside = (level.next()).map(|node| Step::new(node, index, structural));
            }
            if let Some(beside) = beside {
                self.path.push(beside);
                return true;
            }
        }
        false
    }

    /// Go on to the next node that the shape shows, if this is not one.
    fn settle(&mut self, base: usize, back: bool) -> bool {
        loop {
            let found = if self.shape.drops(*self.node().place) {
                self.pass(base, back)
            } else if self.opens(self.path.len()) {
                self.enter(back)
            } else {
                return true;
            };
            if !found {
                return false;
            }
        }
    }

    fn goto_child(&mut self, last: bool) -> bool {
        let base = self.path.len();
        let found = self.enter(last) && self.settle(base, last);
        if !found {
            self.path.truncate(base);
        }
        found
    }

    fn goto_sibling(&mut self, back: bool) -> bool {
        let Some(base) = self.parent_height() else {
            return false;
        };
        let here: Vec<_> = self.path.iter().skip(base).copied().collect();
        let found = self.pass(base, back) && self.settle(base, back);
        if !found {
            self.path.truncate(base);
            self.path.extend(here);
        }
        found
    }

    /// Go to the next node in the order of the text, parents first.
    pub fn goto_next(&mut self) -> bool {
        if self.goto_first_child() {
            return true;
        }
        loop {
            if self.goto_next_sibling() {
                return true;
            }
            if !self.goto_parent() {
                return false;
            }
        }
    }

    /// Go to the first child.
    pub fn goto_first_child(&mut self) -> bool {
        self.goto_child(false)
    }

    /// Go to the last child.
    pub fn goto_last_child(&mut self) -> bool {
        self.goto_child(true)
    }

    /// Go to the next child of the same parent.
    pub fn goto_next_sibling(&mut self) -> bool {
        self.goto_sibling(false)
    }

    /// Go to the previous child of the same parent.
    pub fn goto_prev_sibling(&mut self) -> bool {
        self.goto_sibling(true)
    }

    /// Go to the parent, if the cursor did not start here.
    pub fn goto_parent(&mut self) -> bool {
        let height = self.parent_height();
        self.path.truncate(height.unwrap_or(self.path.len()));
        height.is_some()
    }
}
