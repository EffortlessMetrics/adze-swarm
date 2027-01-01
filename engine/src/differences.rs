//! Visible differences between two trees that Tree-sitter's
//! `get_changed_ranges.c` does not see.
//!
//! C compares the names of the nodes at each character. So it sees nothing if
//! two nodes of the same kind become one, if a node without text comes or goes,
//! or if a node gets another field. Here the trees are two lists of events, the beginnings and ends of
//! their visible nodes, which are the same only if the trees are.

use crate::abi::*;
use crate::cursor::own_field;
use crate::language::Lang;
use crate::length::Length;
use crate::subtree::{Subtree, flag};
use std::collections::VecDeque;

/// How far `leads_to` goes down.
const MAX_CHAIN: usize = 64;

/// The end of a node, or its beginning with what a caller can see of it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Event {
    End,
    Begin {
        symbol: TSSymbol,
        field: TSFieldId,
        /// Extra or missing.
        flags: u16,
    },
}

/// A node that is not open yet.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Front {
    tree: Subtree,
    /// Where the white space before it begins.
    position: Length,
    alias: TSSymbol,
    field: TSFieldId,
}

/// An open node.
struct Open<'a> {
    rest: &'a [Subtree],
    /// The end of the last child so far.
    position: Length,
    structural_index: u32,
    production: u16,
    /// The field that the visible nodes in this hidden one have.
    field: TSFieldId,
    end: Length,
    is_visible: bool,
}

/// What comes next in a tree.
#[derive(Clone, Copy)]
enum Next {
    End(Length),
    Node(Front),
    Nothing,
}

impl Next {
    /// No event to come is before this byte, and the second part puts ends
    /// first.
    fn key(self) -> (u64, bool) {
        match self {
            Self::End(position) => (position.bytes.into(), false),
            Self::Node(front) => {
                let start = front.position.plus(front.tree.padding());
                (start.bytes.into(), true)
            }
            Self::Nothing => (u64::MAX, true),
        }
    }
}

/// Goes over the events of one tree.
struct Events<'a> {
    root: Option<Front>,
    open: Vec<Open<'a>>,
    language: Lang,
    /// Events that were not compared yet.
    queue: VecDeque<(Length, Event)>,
}

impl Events<'_> {
    fn new(root: Subtree, language: Lang) -> Self {
        let root = Front {
            tree: root,
            position: Length::ZERO,
            alias: 0,
            field: 0,
        };
        Self {
            root: Some(root),
            open: Vec::with_capacity(32),
            language,
            queue: VecDeque::new(),
        }
    }

    fn next(&self) -> Next {
        let Some(parent) = self.open.last() else {
            return self.root.map_or(Next::Nothing, Next::Node);
        };
        let Some(&tree) = parent.rest.first() else {
            return Next::End(parent.end);
        };
        let (mut alias, mut field) = (0, 0);
        if !tree.is_extra() {
            let index = parent.structural_index;
            alias = self.language.alias_at(parent.production, index);
            field = own_field(self.language.field_map(parent.production), index);
            if field == 0 {
                field = parent.field;
            }
        }
        Next::Node(Front {
            tree,
            position: parent.position,
            alias,
            field,
        })
    }

    /// Go past the next node.
    fn skip(&mut self, front: Front) {
        let Some(parent) = self.open.last_mut() else {
            self.root = None;
            return;
        };
        parent.rest = parent.rest.get(1..).unwrap_or_default();
        parent.position = parent.position.plus(front.tree.total_size());
        parent.structural_index += u32::from(!front.tree.is_extra());
    }

    /// Open the next node, or close the last one.
    fn step(&mut self) {
        let front = match self.next() {
            Next::Nothing => return,
            Next::Node(front) => front,
            Next::End(end) => {
                if self.open.pop().is_some_and(|node| node.is_visible) {
                    self.queue.push_back((end, Event::End));
                }
                return;
            }
        };
        self.skip(front);
        let tree = front.tree;
        let start = front.position.plus(tree.padding());
        let is_visible = front.alias != 0 || tree.is_visible();
        if is_visible {
            let symbol = if front.alias == 0 {
                tree.symbol()
            } else {
                front.alias
            };
            let event = Event::Begin {
                symbol,
                field: front.field,
                flags: tree.flags() & (flag::EXTRA | flag::MISSING),
            };
            self.queue.push_back((start, event));
        }
        let children = tree.children();
        self.open.push(Open {
            rest: children,
            position: front.position,
            structural_index: 0,
            production: if children.is_empty() {
                0
            } else {
                tree.production_id()
            },
            field: if is_visible { 0 } else { front.field },
            end: start.plus(tree.size()),
            is_visible,
        });
    }
}

/// The open visible nodes of two trees at one place.
#[derive(Default)]
struct Paths {
    /// Of the old tree and of the new one.
    open: [Vec<Event>; 2],
    /// How many are the same, from the root.
    same: usize,
    /// Where the last events are.
    at: Length,
    /// Since where the trees have other nodes.
    since: Option<Length>,
    /// Where they have other nodes, in order.
    found: Vec<(Length, Length)>,
}

impl Paths {
    fn add(&mut self, side: usize, (at, event): (Length, Event)) {
        if at.bytes > self.at.bytes {
            self.settle();
            self.at = at;
        }
        let Some(open) = self.open.get_mut(side) else {
            return;
        };
        if event == Event::End {
            open.pop();
            self.same = self.same.min(open.len());
        } else {
            open.push(event);
        }
    }

    /// All events at this place are there.
    fn settle(&mut self) {
        let [old, new] = &self.open;
        let more = old.iter().zip(new).skip(self.same);
        self.same += more.take_while(|(one, other)| one == other).count();
        let differ = old.len() != self.same || new.len() != self.same;
        match self.since {
            None if differ => self.since = Some(self.at),
            Some(start) if !differ => {
                self.found.push((start, self.at));
                self.since = None;
            }
            _ => {}
        }
    }
}

/// Whether the second node is the first thing in the first one.
fn leads_to(tree: Subtree, other: Subtree) -> bool {
    let first = |tree: &Subtree| tree.children().first().copied();
    (std::iter::successors(first(&tree), first).take(MAX_CHAIN)).any(|child| child == other)
}

/// Where the events of two trees differ, and where the nodes around the text do,
/// each in order.
fn differences(old: Subtree, new: Subtree, language: Lang) -> (Vec<Length>, Vec<(Length, Length)>) {
    let (mut old, mut new) = (Events::new(old, language), Events::new(new, language));
    let (mut places, mut paths) = (Vec::new(), Paths::default());
    loop {
        let (next_old, next_new) = (old.next(), new.next());
        if let (Next::Node(front), Next::Node(other)) = (next_old, next_new)
            && front == other
            && front.tree.total_bytes() > 0
        {
            // The same events come in both.
            compare(
                &mut old.queue,
                &mut new.queue,
                u64::MAX,
                &mut places,
                &mut paths,
            );
            old.skip(front);
            new.skip(other);
            continue;
        }
        let (old_key, new_key) = (next_old.key(), next_new.key());
        let limit = old_key.0.min(new_key.0);
        compare(
            &mut old.queue,
            &mut new.queue,
            limit,
            &mut places,
            &mut paths,
        );
        let (is_old, is_new) = match (next_old, next_new) {
            (Next::Nothing, Next::Nothing) => {
                paths.settle();
                return (places, paths.found);
            }
            _ if old_key != new_key => (old_key < new_key, old_key > new_key),
            // Open the larger one first, so as to find a node that both share.
            (Next::Node(old), Next::Node(new)) => {
                let (size, other) = (old.tree.total_bytes(), new.tree.total_bytes());
                if size != other {
                    (size > other, size < other)
                } else if leads_to(old.tree, new.tree) {
                    (true, false)
                } else {
                    (!leads_to(new.tree, old.tree), true)
                }
            }
            _ => (true, true),
        };
        if is_old {
            old.step();
        }
        if is_new {
            new.step();
        }
    }
}

/// Compare the events before the limit. All of them are known.
fn compare(
    old: &mut VecDeque<(Length, Event)>,
    new: &mut VecDeque<(Length, Event)>,
    limit: u64,
    places: &mut Vec<Length>,
    paths: &mut Paths,
) {
    loop {
        let (first, other) = (old.front(), new.front());
        if let Some(&event) = first
            && first == other
        {
            old.pop_front();
            new.pop_front();
            paths.add(0, event);
            paths.add(1, event);
            continue;
        }
        let first = first.into_iter().chain(other).map(|event| event.0);
        let Some(place) = first.min_by_key(|place| place.bytes) else {
            return;
        };
        if u64::from(place.bytes) >= limit {
            return;
        }
        places.push(place);
        for (side, queue) in [&mut *old, &mut *new].into_iter().enumerate() {
            while let Some(event) = queue.pop_front_if(|event| event.0.bytes <= place.bytes) {
                paths.add(side, event);
            }
        }
    }
}

/// The token or the white space that this place is in: where it begins and ends.
/// A place between two belongs to the one behind it.
fn token_at(root: Subtree, place: u32) -> (Length, Length) {
    let mut position = Length::ZERO;
    let mut tree = root;
    loop {
        let mut after = position;
        // At the end of the text, the last child with text.
        let mut last = None;
        for &child in tree.children() {
            let start = after;
            after = start.plus(child.total_size());
            if after.bytes > start.bytes {
                last = Some((start, child));
            }
            if after.bytes > place {
                break;
            }
        }
        let Some((start, child)) = last else {
            break;
        };
        (position, tree) = (start, child);
    }
    let start = position.plus(tree.padding());
    if start.bytes > place || tree.size().bytes == 0 {
        (position, start)
    } else {
        (start, start.plus(tree.size()))
    }
}

/// Add a range for text that is in other nodes, and one at each place where a
/// visible node begins or ends in one of the trees only and that no range covers
/// or touches. That goes to the end of the token there. The ranges are in order.
pub(crate) fn add_visible_differences(
    old: Subtree,
    new: Subtree,
    language: Lang,
    ranges: &mut Vec<TSRange>,
) {
    let (places, paths) = differences(old, new, language);
    let mut added: Vec<TSRange> = Vec::new();
    let mut rest = ranges.iter().peekable();
    for (start, end) in paths {
        while rest.next_if(|it| it.end_byte < end.bytes).is_some() {}
        if rest
            .peek()
            .is_none_or(|range| range.start_byte > start.bytes)
        {
            added.push(TSRange {
                start_point: start.extent,
                end_point: end.extent,
                start_byte: start.bytes,
                end_byte: end.bytes,
            });
        }
    }
    add(ranges, &mut added);
    let mut rest = ranges.iter().peekable();
    for place in places {
        while rest.next_if(|it| it.end_byte < place.bytes).is_some() {}
        let is_near = |range: &&TSRange| (range.start_byte..=range.end_byte).contains(&place.bytes);
        if rest.peek().is_some_and(is_near) || added.last().is_some_and(|range| is_near(&range)) {
            continue;
        }
        let (start, end) = token_at(new, place.bytes);
        let (start, end) = if end.bytes > place.bytes {
            (place, end)
        } else {
            (start, place)
        };
        added.push(TSRange {
            start_point: start.extent,
            end_point: end.extent,
            start_byte: start.bytes,
            end_byte: end.bytes,
        });
    }
    add(ranges, &mut added);
}

/// Add ranges to others that are in order.
fn add(ranges: &mut Vec<TSRange>, added: &mut Vec<TSRange>) {
    if added.is_empty() {
        return;
    }
    ranges.append(added);
    ranges.sort_by_key(|range| range.start_byte);
    ranges.dedup_by(|range, before| {
        let is_joined = range.start_byte <= before.end_byte;
        if is_joined && range.end_byte > before.end_byte {
            before.end_byte = range.end_byte;
            before.end_point = range.end_point;
        }
        is_joined
    });
}
