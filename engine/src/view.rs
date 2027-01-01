//! Parse text and look at the tree from safe Rust.
//!
//! Tree-sitter's C interface shows only the nodes that have a name. Adze's
//! documents also show the rules that a grammar hides, so a [`Shape`] says
//! which nodes to leave out. Nothing here copies the tree: a [`Node`] is a
//! place in it, and a [`Cursor`] knows the way there.

use crate::abi::*;
use crate::generated::Generated;
use crate::language::Lang;
use crate::language_api::{field_name, symbol_name};
use crate::length::Length;
use crate::parser::{
    StringInput, TSParser, ts_parser_delete, ts_parser_new, ts_parser_parse_with_options,
    ts_parser_set_language,
};
use crate::subtree::{Subtree, flag};
use std::collections::HashMap;
use std::ffi::CStr;
use std::hash::{BuildHasherDefault, Hasher};
use std::ptr::{NonNull, null};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{OnceLock, PoisonError, RwLock};

mod mistakes;
mod parsers;
mod pick;
mod search;

use parsers::Parser;
use pick::HiddenTokens;

pub use crate::query::Passing;
pub use mistakes::{Found, Mistake};
pub use search::{Limits, Numbers, Query};

/// The nodes that a caller sees. The children of the others take their place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    /// Every node, as the parser made it.
    Raw,
    /// The rules of the grammar, with some hidden ones left out. The helpers of
    /// repetitions are never there, because how the parser nests them depends on
    /// its steps and not only on the text. Nor is a hidden rule around a single
    /// node, such as a supertype, unless the two have different fields.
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

    /// Whether the children of a node stand in its place. `field` tells the
    /// field of the node.
    #[inline]
    fn opens(self, node: Node<'_>, field: impl FnOnce() -> TSFieldId) -> bool {
        let (place, flags) = (node.place, node.place.flags());
        if self == Self::Raw
            || flags & flag::VISIBLE != 0
            || node.alias != 0
            || place.child_count() == 0
        {
            return false;
        }
        self == Self::Visible
            || flags & flag::NAMED == 0
            || match content(node.tree, *place) {
                Content::Node => true,
                Content::Field(inner) => [0, inner].contains(&field()),
                Content::List => false,
            }
    }
}

/// What a hidden rule holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Content {
    /// One node without a field.
    Node,
    /// One node, to which the rule or a hidden one in it gives this field.
    Field(TSFieldId),
    /// Anything else.
    List,
}

/// Look into a hidden node that has children.
#[inline]
fn content(tree: &Tree, rule: Subtree) -> Content {
    if rule.child_count() > 1 {
        return Content::List;
    }
    content_of_one(tree, rule)
}

fn content_of_one(tree: &Tree, mut around: Subtree) -> Content {
    // What is there if the next node has no single child.
    let mut found = Content::List;
    while let [only] = around.children() {
        if only.is_extra() {
            break;
        }
        let production = around.production_id();
        if let Some(field) = own_field(tree, production, 0) {
            return Content::Field(field);
        }
        let aliases = tree.language().alias_sequence(production);
        // SAFETY: a sequence has a place for each child that is no extra.
        let is_alias = !aliases.is_null() && unsafe { *aliases } != 0;
        if is_alias || only.is_visible() || only.child_count() == 0 {
            return Content::Node;
        }
        if only.is_named() {
            found = Content::Node;
        }
        around = *only;
    }
    found
}

/// The field that a rule itself gives one of its children. Extras do not count.
#[inline]
fn own_field(tree: &Tree, production: u16, child: usize) -> Option<TSFieldId> {
    // Production 0 has no names.
    if production == 0 {
        return None;
    }
    (tree.language().field_map(production).iter())
        .find(|entry| !entry.inherited && usize::from(entry.child_index) == child)
        .map(|entry| entry.field_id)
}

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
    lists: RwLock<Lists>,
    /// All nodes in the order of the text, parents first, for each shape.
    orders: [OnceLock<Vec<Place>>; 3],
    /// See [`Self::rules_around_one`].
    around_one: OnceLock<Vec<(usize, TSSymbol)>>,
    /// How many nodes searches for a parent have looked at.
    searched: AtomicUsize,
    /// Set if Adze generated the language.
    generated: Option<Generated>,
    hidden_tokens: OnceLock<HiddenTokens>,
}

/// Where the children of a node are, by its number and the shape.
type Lists = HashMap<usize, Box<[Place]>, BuildHasherDefault<NumberHasher>>;

/// Spreads the numbers of nodes, which nobody from outside chooses.
#[derive(Default)]
struct NumberHasher(u64);

impl Hasher for NumberHasher {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_usize(usize::from(*byte));
        }
    }

    fn write_usize(&mut self, number: usize) {
        let mixed = (self.0 ^ number as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = mixed ^ (mixed >> 32);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// A [`Node`] of the same tree.
#[derive(Clone, Copy)]
struct Place {
    /// `None` for the root, which moves with its tree.
    place: Option<NonNull<Subtree>>,
    start: Length,
    alias: TSSymbol,
    field: TSFieldId,
}

impl Place {
    fn of(node: Node<'_>) -> Self {
        let is_root = std::ptr::eq(node.place, &raw const node.tree.tree.root);
        Self {
            place: (!is_root).then(|| NonNull::from(node.place)),
            start: node.start,
            alias: node.alias,
            field: node.field,
        }
    }

    /// The node. This place has to come from the same tree.
    fn node(self, tree: &Tree) -> Node<'_> {
        Node {
            tree,
            place: match self.place {
                // SAFETY: the place is in the arena of the tree, which outlives
                // the node. Nothing there moves or changes.
                Some(place) => unsafe { place.as_ref() },
                None => &tree.tree.root,
            },
            start: self.start,
            alias: self.alias,
            field: self.field,
        }
    }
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

/// Parse a text, which need not be valid UTF-8. With the edited tree of an
/// older text, only the parts that changed are read again. `None` if the text is
/// longer than `u32::MAX` bytes or if the engine does not know the version of
/// the language.
#[must_use]
pub fn parse(language: Lang, text: impl AsRef<[u8]>, old: Option<&Tree>) -> Option<Tree> {
    // SAFETY: the parser and the language are valid, and nobody uses the parser
    // after it is deleted.
    unsafe {
        let parser = ts_parser_new();
        let tree = (ts_parser_set_language(parser, language.as_ptr()))
            .then(|| parse_with(parser, text.as_ref(), old, None));
        ts_parser_delete(parser);
        tree?
    }
}

/// Tells whether to stop. Once the answer is yes, it has to stay so.
pub type Stop = fn() -> bool;

/// The same as [`parse`] for a language that Adze generated, which is faster.
///
/// The parser asks `stop` between its steps, and returns `None` once that says
/// so. It is the progress callback of Tree-sitter.
#[must_use]
pub fn parse_generated(
    language: Generated,
    text: impl AsRef<[u8]>,
    old: Option<&Tree>,
    stop: Option<Stop>,
) -> Option<Tree> {
    let parser = Parser::of(language)?;
    // SAFETY: the parser is valid and has a language.
    let mut tree = unsafe { parse_with(parser.as_ptr(), text.as_ref(), old, stop) };
    if let Some(tree) = &mut tree {
        tree.generated = Some(language);
    }
    // It is gone if the parse panicked.
    parser.wait();
    tree
}

/// # Safety
///
/// The parser is valid, and nobody else uses it.
unsafe fn parse_with(
    parser: *mut TSParser,
    text: &[u8],
    old: Option<&Tree>,
    stop: Option<Stop>,
) -> Option<Tree> {
    /// Asks the function that the payload points to.
    unsafe extern "C" fn ask(state: *mut TSParseState) -> bool {
        // SAFETY: the payload is the one below.
        unsafe { (*(*state).payload.cast::<Stop>())() }
    }
    let options = TSParseOptions {
        payload: stop
            .as_ref()
            .map_or(null(), std::ptr::from_ref)
            .cast_mut()
            .cast(),
        progress_callback: stop.is_some().then_some(ask),
    };
    let mut input = StringInput {
        text: text.as_ptr().cast(),
        length: u32::try_from(text.len()).ok()?,
    };
    let old = old.map_or(null(), |old| &raw const old.tree);
    // SAFETY: the parser, its language and the old tree are valid. The input
    // reads the text, which has that length.
    unsafe {
        let input = input.as_input(ENCODING_UTF8);
        let tree = ts_parser_parse_with_options(parser, old, input, options);
        NonNull::new(tree).map(|tree| Tree::new(*Box::from_raw(tree.as_ptr()), None))
    }
}

impl Tree {
    fn new(tree: TSTree, generated: Option<Generated>) -> Self {
        Self {
            tree,
            lists: RwLock::default(),
            orders: Default::default(),
            around_one: OnceLock::new(),
            searched: AtomicUsize::new(0),
            generated,
            hidden_tokens: OnceLock::new(),
        }
    }

    #[inline]
    fn hidden_tokens(&self) -> HiddenTokens {
        *(self.hidden_tokens).get_or_init(|| HiddenTokens::of(self.language(), self.generated))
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
        Self::new(tree, self.generated)
    }

    /// Move the nodes as this edit moves the text. It counts from the text that
    /// the edits before it left. This is `ts_tree_edit`.
    pub fn edit(&mut self, edit: &TSInputEdit) {
        self.tree.edit(edit);
        // These hold places in the tree as it was.
        self.lists = RwLock::default();
        self.orders = Default::default();
        self.around_one = OnceLock::new();
        *self.searched.get_mut() = 0;
    }

    /// Where the nodes of a newer tree differ from those of this one, which has
    /// the edits that lead to the newer text. This is
    /// `ts_tree_get_changed_ranges`. `None` if the trees are of two languages.
    #[must_use]
    pub fn changed_ranges(&self, newer: &Self) -> Option<Vec<TSRange>> {
        let is_same = self.language().as_ptr() == newer.language().as_ptr();
        is_same.then(|| self.tree.changed_ranges(&newer.tree))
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

    /// A place that is not behind this byte but close to it, with its row and
    /// column: the start or end of the nearest token.
    #[must_use]
    pub fn point_before(&self, byte: usize) -> (usize, TSPoint) {
        let mut found = Length::ZERO;
        let mut inside = Some(self.root());
        while let Some(node) = inside.take() {
            for place in [node.start, node.end()] {
                if place.bytes as usize <= byte {
                    found = place;
                }
            }
            if node.end_byte() > byte {
                let mut level = Level::new(node, 0);
                while let Some((child, _)) = level.advance() {
                    if child.start_byte() > byte {
                        break;
                    }
                    inside = Some(child);
                }
            }
        }
        (found.bytes as usize, found.extent)
    }

    /// Whether searches for parents and siblings have looked at far more nodes
    /// than the tree has. Then another way to them pays.
    #[must_use]
    pub fn is_searched_through(&self) -> bool {
        let nodes = self.tree.root.visible_descendant_count() as usize;
        self.searched.load(Relaxed) / SEARCHES > nodes + 1024
    }

    /// All nodes in the order of the text, parents first. The first use lists
    /// them.
    fn order(&self, shape: Shape) -> &[Place] {
        let [raw, rules, visible] = &self.orders;
        let order = match shape {
            Shape::Raw => raw,
            Shape::Rules => rules,
            Shape::Visible => visible,
        };
        order.get_or_init(|| {
            let mut order = vec![Place::of(self.root())];
            self.each_below(shape, |node, opens| {
                if !opens {
                    order.push(Place::of(node));
                }
            });
            order.shrink_to_fit();
            order
        })
    }

    /// Look at all nodes below the root in the order of the text, parents
    /// first. Says for each whether its children stand in its place.
    fn each_below<'t>(&'t self, shape: Shape, mut see: impl FnMut(Node<'t>, bool)) {
        let mut outer = Vec::new();
        let mut level = Level::new(self.root(), 0);
        loop {
            let Some((mut node, structural)) = level.advance() else {
                let Some(next) = outer.pop() else { break };
                level = next;
                continue;
            };
            let opens = shape.opens(node, || level.field(node, structural));
            if !opens && shape.drops(*node.place) {
                continue;
            }
            node.field = level.field(node, structural);
            see(node, opens);
            if !node.is_token() {
                let inner = Level::new(node, if opens { node.field } else { 0 });
                outer.push(std::mem::replace(&mut level, inner));
            }
        }
    }

    /// The rules that [`Shape::Rules`] leaves out because they only hold one
    /// node: the number of that node and the symbol of the rule, in the order
    /// of the text and from the outside. The first use lists them.
    #[must_use]
    pub fn rules_around_one(&self) -> &[(usize, TSSymbol)] {
        self.around_one.get_or_init(|| {
            let (mut found, mut open) = (Vec::new(), Vec::new());
            let mut number = 0;
            self.each_below(Shape::Rules, |node, opens| {
                if !opens {
                    number += 1;
                    found.extend(open.drain(..).map(|symbol| (number, symbol)));
                } else if node.place.is_named() {
                    open.push(node.symbol());
                }
            });
            found.shrink_to_fit();
            found
        })
    }

    /// The node with this number in the order of the text, parents first.
    #[must_use]
    pub fn node_at(&self, shape: Shape, number: usize) -> Option<Node<'_>> {
        let place = self.order(shape).get(number)?;
        Some(place.node(self))
    }

    /// The number of a node for [`Self::node_at`]. None if the shape leaves it
    /// out.
    #[must_use]
    pub fn number_of(&self, shape: Shape, node: Node<'_>) -> Option<usize> {
        let order = self.order(shape);
        let searched = Place::of(node).place;
        let first = order.partition_point(|place| place.start.bytes < node.start.bytes);
        let here = order.get(first..)?.iter();
        let index = here
            .take_while(|place| place.start.bytes == node.start.bytes)
            .position(|place| place.place == searched)?;
        Some(first + index)
    }

    /// Look at the list of the children of a node. The first use makes it.
    fn in_list<T>(&self, node: Node<'_>, shape: Shape, see: impl FnOnce(&[Place]) -> T) -> T {
        // Nodes lie at multiples of eight.
        let key = node.id() | shape as usize;
        let known = self.lists.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(list) = known.get(&key) {
            return see(list);
        }
        drop(known);
        let list: Box<[Place]> = node.children(shape).map(Place::of).collect();
        let seen = see(&list);
        let mut lists = self.lists.write().unwrap_or_else(PoisonError::into_inner);
        lists.insert(key, list);
        seen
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
            self.tree.language().symbol_metadata(self.alias).named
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

    /// How many children there are.
    #[must_use]
    #[inline]
    pub fn child_count(self, shape: Shape) -> usize {
        let mut count = 0;
        if self.place.child_count() == 0 || pick::count(self, shape, &mut count) {
            return count;
        }
        self.tree.in_list(self, shape, <[Place]>::len)
    }

    /// A child by its number.
    #[must_use]
    #[inline]
    pub fn child(self, shape: Shape, index: usize) -> Option<Self> {
        pick::child(self, shape, index).unwrap_or_else(|_| {
            let child = (self.tree).in_list(self, shape, |list| list.get(index).copied());
            child.map(|child| child.node(self.tree))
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
        self.path_in(shape, self.tree.root())
    }

    /// The way from another node of this tree to this one. It is empty if this
    /// node is not below the other one.
    #[must_use]
    pub fn path_in(self, shape: Shape, root: Self) -> Cursor<'t> {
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
                looked += 1;
                match resume.next() {
                    Some(child) if child.start.bytes > self.start.bytes => break None,
                    Some(child) if child == self => {
                        // The names depend on the shape.
                        path.push(Step::new(child, resume, shape));
                        self.tree.searched.fetch_add(looked, Relaxed);
                        return Cursor {
                            shape,
                            start: root,
                            path,
                        };
                    }
                    Some(child) if child.end().bytes >= self.end().bytes && !child.is_token() => {
                        break Some(Step::new(child, resume.clone(), shape));
                    }
                    Some(_) => {}
                    None => break None,
                }
            };
            if let Some(step) = found {
                resume = Level::new(step.node, step.node.label(shape));
                path.push(step);
            } else {
                // Steps lead back only for nodes without text.
                let Some(step) = path.pop() else { break };
                resume = step.rest;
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
        if shape.opens(self, || self.field) {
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

// SAFETY: the aliases are constant, like the rest of the language, and the
// other fields can go to other threads.
unsafe impl Send for Level<'_> {}
// SAFETY: as above.
unsafe impl Sync for Level<'_> {}

/// Callers can send and share all of these, so that stays as it is.
const _: () = {
    const fn is_free<T: Send + Sync>() {}
    is_free::<Tree>();
    is_free::<Node<'_>>();
    is_free::<Cursor<'_>>();
};

impl std::fmt::Debug for Level<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Level({} of {})", self.index, self.list.len())
    }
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

impl<'t> Level<'t> {
    /// The next node without its field, and its number without extras.
    #[inline]
    fn advance(&mut self) -> Option<(Node<'t>, u32)> {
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
        let structural = self.structural;
        if !place.is_extra() {
            if !self.aliases.is_null() {
                // SAFETY: a sequence has a place for each child that is no
                // extra.
                node.alias = unsafe { *self.aliases.add(structural as usize) };
            }
            self.structural += 1;
        }
        self.index += 1;
        self.position = start.plus(place.size());
        Some((node, structural))
    }

    /// The field of a node that [`Self::advance`] gave.
    #[inline]
    fn field(&self, node: Node<'t>, structural: u32) -> TSFieldId {
        if node.is_extra() {
            return 0;
        }
        let own = (self.fields.iter())
            .find(|entry| !entry.inherited && u32::from(entry.child_index) == structural);
        own.map_or(self.outer, |entry| entry.field_id)
    }

    /// Whether the node behind or before the last one has no text.
    #[inline]
    fn is_empty_beside(&self, back: bool) -> bool {
        let index = self.index as usize;
        let index = if back { index.wrapping_sub(2) } else { index };
        (self.list.get(index)).is_some_and(|place| place.size().bytes == 0)
    }

    /// Whether there are no more nodes.
    #[inline]
    fn is_done(&self) -> bool {
        self.index as usize >= self.list.len()
    }
}

impl<'t> Iterator for Level<'t> {
    type Item = Node<'t>;

    #[inline]
    fn next(&mut self) -> Option<Node<'t>> {
        let (mut node, structural) = self.advance()?;
        node.field = self.field(node, structural);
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
        self.nth(0)
    }

    #[inline]
    fn nth(&mut self, count: usize) -> Option<Node<'t>> {
        self.skip_to(count).ok()
    }
}

impl<'t> Children<'t> {
    /// The child behind the next `count`, or how many of these are missing.
    #[inline]
    fn skip_to(&mut self, mut count: usize) -> Result<Node<'t>, usize> {
        loop {
            let Some((mut node, structural)) = self.level.advance() else {
                self.level = self.outer.pop().ok_or(count)?;
                continue;
            };
            if (self.shape).opens(node, || self.level.field(node, structural)) {
                let field = self.level.field(node, structural);
                let inner = Level::new(node, field);
                self.outer.push(std::mem::replace(&mut self.level, inner));
            } else if count > 0 {
                count -= usize::from(!self.shape.drops(*node.place));
            } else if !self.shape.drops(*node.place) {
                node.field = self.level.field(node, structural);
                return Ok(node);
            }
        }
    }
}

/// A node on the way from the start of a cursor to the current one.
#[derive(Clone, Debug)]
struct Step<'t> {
    node: Node<'t>,
    /// The nodes behind it in the same list.
    rest: Level<'t>,
    /// Whether its children stand in its place.
    opens: bool,
}

impl<'t> Step<'t> {
    #[inline]
    fn new(node: Node<'t>, rest: Level<'t>, shape: Shape) -> Self {
        Self {
            node,
            rest,
            opens: shape.opens(node, || node.field),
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

    /// The child of the start that is the current node or has it inside.
    #[must_use]
    pub fn first_shown(&self) -> Option<Node<'t>> {
        let height = (1..=self.path.len()).find(|height| !self.opens(*height))?;
        Some(self.at(height))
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
    #[inline]
    fn level(&self, height: usize) -> Level<'t> {
        match height.checked_sub(1).and_then(|index| self.path.get(index)) {
            Some(step) => Level::new(step.node, if step.opens { step.node.field } else { 0 }),
            None => Level::new(self.start, 0),
        }
    }

    /// Whether the children of the step at this height stand in its place.
    #[inline]
    fn opens(&self, height: usize) -> bool {
        (height.checked_sub(1).and_then(|index| self.path.get(index)))
            .is_some_and(|step| step.opens)
    }

    /// The height of the shown node around the current one.
    #[inline]
    fn parent_height(&self) -> Option<usize> {
        let mut height = self.path.len().checked_sub(1)?;
        while self.opens(height) {
            height -= 1;
        }
        Some(height)
    }

    /// Go to the first or last child, whether shown or not.
    #[inline]
    fn enter(&mut self, last: bool) -> bool {
        if self.node().is_token() {
            return false;
        }
        let mut level = self.level(self.path.len());
        let mut found = level.next();
        while last && !level.is_done() {
            found = level.next();
        }
        self.path
            .extend(found.map(|node| Step::new(node, level, self.shape)));
        found.is_some()
    }

    /// Go to the node beside the current one, whether shown or not. It can be
    /// in another list, but is also below the step at the height `base`.
    /// Without such a node the cursor stays where it is.
    #[inline]
    fn pass(&mut self, base: usize, back: bool) -> bool {
        let inside = self.path.get(base..).unwrap_or_default();
        let has_more = |step: &Step<'_>| {
            if back {
                step.rest.index > 1
            } else {
                !step.rest.is_done()
            }
        };
        let Some(index) = inside.iter().rposition(has_more) else {
            return false;
        };
        let height = base + index;
        self.path.truncate(height + 1);
        let mut before = back.then(|| self.level(height));
        let Some(step) = self.path.last_mut() else {
            return false;
        };
        let found = if let Some(level) = &mut before {
            let wanted = step.rest.index - 1;
            let mut found = level.next();
            while level.index < wanted {
                found = level.next();
            }
            step.rest = level.clone();
            found
        } else {
            step.rest.next()
        };
        let Some(node) = found else { return false };
        step.node = node;
        step.opens = self.shape.opens(node, || node.field);
        true
    }

    /// Go on to the next node that the shape shows, if this is not one.
    #[inline]
    fn settle(&mut self, base: usize, back: bool) -> bool {
        loop {
            let found = match self.path.last() {
                Some(step) if step.opens => self.enter(back),
                Some(step) if self.shape.drops(*step.node.place) => self.pass(base, back),
                _ => return true,
            };
            if !found {
                return false;
            }
        }
    }

    #[inline]
    fn goto_child(&mut self, last: bool) -> bool {
        let base = self.path.len();
        let found = self.enter(last) && self.settle(base, last);
        if !found {
            self.path.truncate(base);
        }
        found
    }

    #[inline]
    fn goto_sibling(&mut self, back: bool) -> bool {
        let Some(base) = self.parent_height() else {
            return false;
        };
        let inside = self.path.get(base..).unwrap_or_default();
        // Only nodes without text can turn out to show nothing.
        let can_fail = |step: &Step<'_>| step.rest.is_empty_beside(back);
        let here = if inside.iter().any(can_fail) {
            inside.to_vec()
        } else {
            Vec::new()
        };
        let found = self.pass(base, back) && self.settle(base, back);
        if !found && !here.is_empty() {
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
