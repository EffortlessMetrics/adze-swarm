//! The shape of a repetition after an edit.
//!
//! How a balanced list is put together depends on the number of its elements,
//! and it does not change if an edit leaves that as it is. So most often the
//! list of the old tree shows what a parse from the start would give, and only
//! the parts on the way to a changed element are new.

use crate::abi::TSSymbol;
use crate::arena::Arena;
use crate::language::Lang;
use crate::subtree::{STATE_NONE, Subtree, flag};
use std::collections::VecDeque;

/// A piece of a list. In the order of the text, a part gives the pieces of its
/// first child, its middle and the pieces of its last child.
#[derive(Clone, Copy)]
enum Piece {
    /// An element, or a part as a whole.
    Tree(Subtree),
    /// What this part has between its first and its last child.
    Middle(Subtree),
}

impl Piece {
    /// Whether the piece of the new list is the one of the old list.
    fn is(self, old: Self) -> bool {
        match (self, old) {
            (Self::Tree(tree), Self::Tree(old)) => tree == old,
            (Self::Middle(part), Self::Middle(old)) => {
                part == old
                    || part.production_id() == old.production_id()
                        && (part.is_list() || !old.is_list())
                        && middle(part) == middle(old)
            }
            _ => false,
        }
    }
}

/// What is between the first and the last child.
fn middle<'a>(part: Subtree) -> &'a [Subtree] {
    match part.children() {
        [_, middle @ .., _] => middle,
        _ => &[],
    }
}

/// The pieces of a list that are not compared yet.
struct Pieces {
    symbol: TSSymbol,
    rest: VecDeque<Piece>,
    /// The parts that were taken apart.
    opened: Vec<Subtree>,
}

impl Pieces {
    fn new(root: Subtree) -> Self {
        Self {
            symbol: root.symbol(),
            rest: VecDeque::from([Piece::Tree(root)]),
            opened: Vec::new(),
        }
    }

    fn end(&self, is_front: bool) -> Option<Piece> {
        let end = if is_front {
            self.rest.front()
        } else {
            self.rest.back()
        };
        end.copied()
    }

    fn take(&mut self, is_front: bool) -> Option<Piece> {
        if is_front {
            self.rest.pop_front()
        } else {
            self.rest.pop_back()
        }
    }

    /// The size of the part at this end. None if something else is there.
    fn part_size(&self, is_front: bool) -> Option<u32> {
        match self.end(is_front) {
            Some(Piece::Tree(tree)) if tree.is_part_of(self.symbol) => Some(tree.total_bytes()),
            _ => None,
        }
    }

    /// Take the part at this end apart.
    fn open(&mut self, is_front: bool) {
        let Some(Piece::Tree(part)) = self.take(is_front) else {
            return;
        };
        self.opened.push(part);
        if let [first, .., last] = *part.children() {
            let pieces = [Piece::Tree(first), Piece::Middle(part), Piece::Tree(last)];
            if is_front {
                for piece in pieces.into_iter().rev() {
                    self.rest.push_front(piece);
                }
            } else {
                self.rest.extend(pieces);
            }
        }
    }

    /// Take all parts apart. Returns the pieces.
    fn open_all(&mut self) -> Vec<Piece> {
        let mut pieces = Vec::new();
        while let Some(piece) = self.end(true) {
            if self.part_size(true).is_some() {
                self.open(true);
            } else {
                pieces.push(piece);
                self.take(true);
            }
        }
        pieces
    }
}

/// Pass over the pieces at one end that are the same in both lists. Returns
/// their number.
fn skip_same(new: &mut Pieces, old: &mut Pieces, is_front: bool) -> usize {
    let mut count = 0;
    while let (Some(one), Some(other)) = (new.end(is_front), old.end(is_front)) {
        if one.is(other) {
            new.take(is_front);
            old.take(is_front);
            count += 1;
            continue;
        }
        // The larger one can have the other one in it.
        let sizes = (new.part_size(is_front), old.part_size(is_front));
        if sizes == (None, None) {
            break;
        }
        if sizes.0 >= sizes.1 {
            new.open(is_front);
        }
        if sizes.1 >= sizes.0 {
            old.open(is_front);
        }
    }
    count
}

/// The first part of a list in the order of the text.
fn first_part(root: Subtree) -> Subtree {
    let symbol = root.symbol();
    let mut part = root;
    while let Some(&first) = part.children().first()
        && first.is_part_of(symbol)
    {
        part = first;
    }
    part
}

/// A child of a new part.
struct Made {
    tree: Subtree,
    /// The list that is made has the only reference to it.
    is_part: bool,
    /// The element that it begins with, if that is not from the old list.
    start: Option<Subtree>,
    /// Whether the list begins with it.
    is_first: bool,
}

/// The list `root` with the shape of the list `old`, which is that of a parse
/// from the start. Returns none if it does not have as many elements or if
/// something else is unusual. The caller gets a reference, and keeps that to
/// `root`.
pub(crate) fn like(
    root: Subtree,
    old_root: Subtree,
    language: Lang,
    arena: &mut Arena,
) -> Option<Subtree> {
    let symbol = root.symbol();
    let first_part = first_part(root);
    let start = if first_part.is_list() {
        (first_part.list_state(), first_part.is_rival())
    } else {
        (STATE_NONE, true)
    };
    let (mut new, mut old) = (Pieces::new(root), Pieces::new(old_root));
    let first = skip_same(&mut new, &mut old, true);
    skip_same(&mut new, &mut old, false);
    let (new, old_pieces) = (new.open_all(), old.open_all());
    let is_alike = |(&one, &other): (&Piece, &Piece)| match (one, other) {
        // What the shape depends on.
        (Piece::Tree(tree), Piece::Tree(old)) => {
            (tree.symbol() == symbol) == (old.symbol() == symbol)
                && tree.repeat_depth() == old.repeat_depth()
                && tree.child_count().min(2) == old.child_count().min(2)
        }
        (Piece::Middle(part), Piece::Middle(old)) => part.is_list() || !old.is_list(),
        _ => false,
    };
    if new.len() != old_pieces.len() || !new.iter().zip(&old_pieces).all(is_alike) {
        return None;
    }

    enum Step {
        Visit(Subtree),
        Middle,
        Build(Subtree),
    }
    let mut opened = old.opened;
    opened.sort_unstable_by_key(|part| part.address());
    let is_open = |tree: Subtree| {
        let place = opened.binary_search_by_key(&tree.address(), |part| part.address());
        !tree.is_inline() && place.is_ok()
    };
    let mut new = new.into_iter();
    let mut skip = first;
    let mut next = || {
        if skip > 0 {
            skip -= 1;
            None
        } else {
            new.next()
        }
    };
    let mut steps = vec![Step::Visit(old_root)];
    let (mut made, mut middles, mut children) = (Vec::<Made>::new(), Vec::new(), Vec::new());
    let mut is_right = true;
    while let Some(step) = steps.pop() {
        match step {
            Step::Visit(tree) if is_open(tree) => {
                if let [first, .., last] = *tree.children() {
                    steps.extend([
                        Step::Build(tree),
                        Step::Visit(last),
                        Step::Middle,
                        Step::Visit(first),
                    ]);
                }
            }
            Step::Visit(tree) => {
                let start = match next() {
                    Some(Piece::Tree(tree)) => Some(tree),
                    _ => None,
                };
                made.push(Made {
                    tree: start.unwrap_or(tree),
                    is_part: false,
                    start,
                    is_first: made.is_empty(),
                });
            }
            Step::Middle => middles.push(match next() {
                Some(Piece::Middle(part)) => Some(part),
                _ => None,
            }),
            Step::Build(part) => {
                let (Some(last), Some(first)) = (made.pop(), made.pop()) else {
                    return None;
                };
                let new_part = middles.pop().flatten();
                let base = new_part.unwrap_or(part);
                if first.is_first && part.is_list() {
                    is_right &= start == (part.list_state(), part.is_rival());
                }
                children.clear();
                children.push(first.tree);
                children.extend_from_slice(middle(base));
                children.push(last.tree);
                if new_part.is_none()
                    && children == part.children()
                    && part.flags() & flag::HAS_CHANGES == 0
                {
                    made.push(Made {
                        tree: part,
                        is_part: false,
                        start: None,
                        is_first: first.is_first,
                    });
                    continue;
                }
                for (index, child) in children.iter().enumerate() {
                    if !(index == 0 && first.is_part || index + 1 == children.len() && last.is_part)
                    {
                        child.retain(arena);
                    }
                }
                let (state, is_rival) = match first.start {
                    Some(element) if element.child_count() > 0 && !first.is_first => {
                        (element.list_state(), element.is_rival())
                    }
                    _ => (part.list_state(), part.is_rival()),
                };
                // Without a state, other parts would lose theirs too.
                let has_state = (state != STATE_NONE) || first.is_first;
                is_right &= has_state || !part.is_list();
                let tree = base.with_children(&children, arena);
                // SAFETY: the node is new, and the caller has the lock.
                unsafe {
                    let header = tree.header_mut();
                    header.flags &= !(flag::HAS_CHANGES | flag::RIVAL | flag::LIST);
                    if part.is_list() {
                        header.parse_state = state;
                        header.flags |= flag::LIST | (flag::RIVAL * u16::from(is_rival));
                    } else {
                        header.parse_state = STATE_NONE;
                        header.flags |= flag::RIVAL;
                    }
                    tree.summarize_children(language);
                }
                made.push(Made {
                    tree,
                    is_part: true,
                    start: first.start,
                    is_first: first.is_first,
                });
            }
        }
    }
    let result = made.pop()?;
    if !result.is_part {
        result.tree.retain(arena);
    }
    if !is_right {
        result.tree.release(arena);
        return None;
    }
    Some(result.tree)
}
