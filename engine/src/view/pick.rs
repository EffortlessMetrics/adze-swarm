//! Children by their number.
//!
//! A caller who goes through a tree with numbers alone asks for each child of a
//! node, and each time the way starts at the first one. So this keeps nothing,
//! allocates nothing and looks only at what decides where the child is. It gives
//! up if that takes long. Then a list of the children pays.

use super::{Node, Shape, Tree};
use crate::abi::{SYM_END, TSFieldId, TSSymbol};
use crate::generated::{Generated, LexState};
use crate::language::Lang;
use crate::subtree::{Subtree, flag};
use std::sync::{PoisonError, RwLock};

/// How many hidden nodes to enter.
const STEPS: u32 = 32;

/// How many hidden nodes to enter inside each other, if the child may be behind
/// them.
const DEPTH: u32 = 12;

/// A child behind so many others is found in the list, if nobody has counted
/// the children of the hidden nodes among them.
const MANY: usize = 16;

/// So is one behind so many others of the same node.
const LONG: usize = 64;

/// It took too long.
pub(super) struct TooLong;

/// The tokens of a language that Tree-sitter does not show. [`Shape::Visible`]
/// shows them, so nobody has counted the children of a hidden node that has
/// some. Tree-sitter's own count is right for all other nodes.
#[derive(Clone, Copy)]
pub(super) enum HiddenTokens {
    None,
    /// Only the external scanner reads them. Nodes know whether it did.
    Scanned,
    Any,
}

impl HiddenTokens {
    pub(super) fn of(language: Lang, generated: Option<Generated>) -> Self {
        static KNOWN: RwLock<Vec<(usize, HiddenTokens)>> = RwLock::new(Vec::new());
        let Some(generated) = generated else {
            return Self::find(language, None);
        };
        let address = language.as_ptr().addr();
        let known = KNOWN.read().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, found)) = known.iter().find(|(other, _)| *other == address) {
            return *found;
        }
        drop(known);
        let found = Self::find(language, Some(generated));
        let mut known = KNOWN.write().unwrap_or_else(PoisonError::into_inner);
        known.push((address, found));
        found
    }

    fn find(language: Lang, generated: Option<Generated>) -> Self {
        let is_hidden = |symbol: TSSymbol| !language.symbol_metadata(symbol).visible;
        if !(1..language.token_count() as TSSymbol).any(is_hidden) {
            return Self::None;
        }
        let Some(generated) = generated else {
            return Self::Any;
        };
        let language = generated.language();
        let mut read = (language.keyword_lexer.iter())
            .chain([&language.lexer])
            .flat_map(|lexer| lexer.states)
            .map(|state| state.accept)
            .filter(|symbol| *symbol != LexState::NO_TOKEN && *symbol != SYM_END);
        if read.any(is_hidden) {
            Self::Any
        } else {
            Self::Scanned
        }
    }

    /// Whether the node has no hidden token. Recovery can also add one.
    #[inline]
    fn are_not_in(self, tree: Subtree, flags: u16) -> bool {
        match self {
            Self::None => true,
            Self::Scanned => flags & flag::EXTERNAL_TOKENS == 0 && tree.error_cost() == 0,
            Self::Any => false,
        }
    }
}

/// The names that the parent gives the children of one node.
#[derive(Clone, Copy)]
struct Names {
    aliases: *const TSSymbol,
    /// Without extras.
    structural: usize,
}

impl Names {
    #[inline]
    fn new(tree: &Tree, parent: Subtree) -> Self {
        let production = parent.production_id();
        Self {
            aliases: tree.language().alias_sequence(production),
            structural: 0,
        }
    }

    /// The alias of the next child.
    #[inline]
    fn next(&mut self, flags: u16) -> TSSymbol {
        if flags & flag::EXTRA != 0 {
            return 0;
        }
        let index = self.structural;
        self.structural += 1;
        if self.aliases.is_null() {
            return 0;
        }
        // SAFETY: a sequence has a place for each child that is no extra.
        unsafe { *self.aliases.add(index) }
    }
}

/// What a child is for a shape.
enum Sort {
    Shown,
    /// Its children stand in its place.
    Opens,
    Dropped,
}

impl Shape {
    #[inline]
    fn sort(self, tree: Subtree, flags: u16, alias: TSSymbol) -> Sort {
        let shown = match self {
            Self::Raw => return Sort::Shown,
            Self::Rules => flag::VISIBLE | flag::NAMED,
            Self::Visible => flag::VISIBLE,
        };
        // The end of the text has the flag for a name.
        if alias != 0 || flags & flag::VISIBLE != 0 {
            Sort::Shown
        } else if tree.child_count() == 0 {
            if tree.symbol() == SYM_END {
                Sort::Dropped
            } else {
                Sort::Shown
            }
        } else if flags & shown != 0 {
            Sort::Shown
        } else {
            Sort::Opens
        }
    }
}

/// Add the number of children. Whether that was quick.
pub(super) fn count(node: Node<'_>, shape: Shape, count: &mut usize) -> bool {
    let mut steps = STEPS;
    count_in(node.tree, *node.place, shape, count, &mut steps, DEPTH)
}

fn count_in(
    tree: &Tree,
    mut parent: Subtree,
    shape: Shape,
    count: &mut usize,
    steps: &mut u32,
    depth: u32,
) -> bool {
    let hidden = if shape == Shape::Visible {
        tree.hidden_tokens()
    } else {
        HiddenTokens::Any
    };
    'parent: loop {
        if hidden.are_not_in(parent, parent.flags()) {
            *count += parent.visible_child_count() as usize;
            return true;
        }
        let children = parent.children();
        // Most hidden nodes only hold one other node.
        if let [only] = children
            && only.is_visible()
        {
            *count += 1;
            return true;
        }
        if children.len() > LONG {
            return false;
        }
        let mut names = Names::new(tree, parent);
        for child in children {
            let flags = child.flags();
            let alias = names.next(flags);
            match shape.sort(*child, flags, alias) {
                Sort::Shown => *count += 1,
                Sort::Dropped => {}
                Sort::Opens => {
                    if *steps == 0 {
                        return false;
                    }
                    *steps -= 1;
                    if children.len() == 1 {
                        parent = *child;
                        continue 'parent;
                    }
                    if depth == 0 || !count_in(tree, *child, shape, count, steps, depth - 1) {
                        return false;
                    }
                }
            }
        }
        return true;
    }
}

/// The child with this number, if there is one.
pub(super) fn child(
    node: Node<'_>,
    shape: Shape,
    mut index: usize,
) -> Result<Option<Node<'_>>, TooLong> {
    if node.is_token() {
        return Ok(None);
    }
    let hidden = if shape == Shape::Visible {
        node.tree.hidden_tokens()
    } else {
        HiddenTokens::Any
    };
    if index >= MANY && !hidden.are_not_in(*node.place, node.place.flags()) {
        return Err(TooLong);
    }
    let mut steps = STEPS;
    let (mut parent, mut outer) = (node, 0);
    'parent: loop {
        if index >= LONG && parent.place.child_count() as usize > LONG {
            return Err(TooLong);
        }
        let mut names = Names::new(parent.tree, *parent.place);
        let (mut position, mut is_first) = (parent.start, true);
        for place in parent.place.children() {
            // One look at the node for all that decides where the child is.
            let (flags, padding, size) = if place.is_inline() {
                (place.flags(), place.padding(), place.size())
            } else {
                let header = place.header();
                (header.flags, header.padding, header.size)
            };
            let structural = names.structural;
            let alias = names.next(flags);
            let start = if is_first {
                parent.start
            } else {
                position.plus(padding)
            };
            is_first = false;
            position = start.plus(size);
            let found = || {
                let field = if flags & flag::EXTRA != 0 {
                    0
                } else {
                    own_field(parent, structural).unwrap_or(outer)
                };
                Node {
                    tree: parent.tree,
                    place,
                    start,
                    alias,
                    field,
                }
            };
            match shape.sort(*place, flags, alias) {
                Sort::Shown if index == 0 => return Ok(Some(found())),
                Sort::Shown => index -= 1,
                Sort::Dropped => {}
                Sort::Opens => {
                    steps = steps.checked_sub(1).ok_or(TooLong)?;
                    // Hidden tokens only make it more.
                    let mut count = if shape == Shape::Visible {
                        place.visible_child_count() as usize
                    } else {
                        0
                    };
                    if index >= count && !hidden.are_not_in(*place, flags) {
                        count = 0;
                        if !count_in(parent.tree, *place, shape, &mut count, &mut steps, DEPTH) {
                            return Err(TooLong);
                        }
                    }
                    if index < count {
                        parent = found();
                        outer = parent.field;
                        continue 'parent;
                    }
                    index -= count;
                }
            }
        }
        return Ok(None);
    }
}

/// The field that a parent itself gives one of its children.
#[inline]
fn own_field(parent: Node<'_>, structural: usize) -> Option<TSFieldId> {
    let production = parent.place.production_id();
    // Production 0 has no names.
    if production == 0 {
        return None;
    }
    (parent.tree.language().field_map(production).iter())
        .find(|entry| !entry.inherited && usize::from(entry.child_index) == structural)
        .map(|entry| entry.field_id)
}
