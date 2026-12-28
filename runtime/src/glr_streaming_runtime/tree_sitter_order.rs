//! Choose between unranked readings as Tree-sitter does.
//!
//! When two readings have the same dynamic precedence, Tree-sitter keeps the
//! one whose stack was in front when the two joined. If they differ in the
//! number of children, it keeps the smaller node. The first case depends on
//! how its loop orders the stacks, and no rule over two finished trees
//! reproduces it. Authors of published grammars test against that choice, so
//! this module replays the loop over the tokens of a finished parse.
//!
//! The replay needs no lexer and no recovery. Its tree is only a preference
//! among readings that already tie, so a replay that fails costs nothing but
//! the preference. The comments name the functions of Tree-sitter's
//! `parser.c` and `stack.c` that each step follows.

use adze_glr_core::{Action, Forest, ParseTable};
use adze_ir::{RuleId, StateId, SymbolId};
use smallvec::{SmallVec, smallvec};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// `MAX_VERSION_COUNT`: stacks that survive a token.
const MAX_STACKS: usize = 6;
/// `MAX_VERSION_COUNT_OVERFLOW`: more stacks allowed within one token.
const MAX_EXTRA_STACKS: usize = 4;
/// `MAX_LINK_COUNT`: ways down from one stack node.
const MAX_LINKS: usize = 8;
/// `MAX_ITERATOR_COUNT`: paths followed by one reduction.
const MAX_PATHS: usize = 64;
/// Subtrees per token before the replay gives up.
const MAX_TREES_PER_TOKEN: usize = 1 << 10;

/// Symbol and byte span of a forest node.
pub(super) type NodeKey = (u32, u32, u32);

/// The children that Tree-sitter would give each node.
pub(super) struct TreeSitterOrder(HashMap<NodeKey, Vec<NodeKey>>);

impl TreeSitterOrder {
    /// Replay the parse that produced `root`. `primary_states` maps each state
    /// to the first one that Tree-sitter would not tell apart.
    pub(super) fn new(
        forest: &Forest,
        root: u32,
        table: &ParseTable,
        primary_states: &[u16],
    ) -> Option<Self> {
        let tokens = Tokens::new(forest, root);
        let mut replay = Replay::new(table, primary_states, tokens);
        let tree = replay.run()?;
        replay.children(tree).map(Self)
    }

    /// Whether Tree-sitter would build `node` from `children`.
    pub(super) fn prefers(
        &self,
        node: NodeKey,
        children: impl ExactSizeIterator<Item = NodeKey>,
    ) -> bool {
        self.0.get(&node).is_some_and(|known| {
            known.len() == children.len() && known.iter().copied().eq(children)
        })
    }
}

pub(super) fn node_key(forest: &Forest, id: u32) -> NodeKey {
    let view = forest.view();
    let span = view.span(id);
    (view.kind(id), span.start, span.end)
}

/// Every token of the surviving readings.
struct Tokens {
    /// Tokens by start: end and symbol.
    at: HashMap<u32, SmallVec<[(u32, u32); 1]>>,
    /// Where the text after a token goes on, past any extras.
    after: HashMap<u32, SmallVec<[u32; 1]>>,
    count: usize,
    end: u32,
}

impl Tokens {
    fn new(forest: &Forest, root: u32) -> Self {
        let view = forest.view();
        let whole = view.span(root);
        let mut tokens = Self {
            at: HashMap::new(),
            after: HashMap::new(),
            count: 0,
            end: whole.end,
        };
        tokens.continues(0, whole.start);
        let mut seen = HashSet::from([root]);
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            if forest.reduction_rule(id).is_none() {
                let (kind, start, end) = node_key(forest, id);
                let known = tokens.at.entry(start).or_default();
                if !known.contains(&(end, kind)) {
                    known.push((end, kind));
                    tokens.count += 1;
                }
                continue;
            }
            let later = forest.later_derivations(id).iter();
            let later = later.map(|(children, _)| children.as_slice());
            for children in std::iter::once(view.best_children(id)).chain(later) {
                for pair in children.windows(2) {
                    if let &[left, right] = pair {
                        tokens.continues(view.span(left).end, view.span(right).start);
                    }
                }
                pending.extend(children.iter().copied().filter(|&child| seen.insert(child)));
            }
        }
        for starts in tokens.after.values_mut() {
            starts.sort_unstable();
        }
        tokens
    }

    fn continues(&mut self, end: u32, start: u32) {
        let starts = self.after.entry(end).or_default();
        if !starts.contains(&start) {
            starts.push(start);
        }
    }

    /// The token that a stack in `state` reads after byte `end`. A scanner
    /// goes before the lexer, so a token without text comes first.
    fn next(&self, states: &States<'_>, state: StateId, end: u32) -> Option<NodeKey> {
        let usable = |symbol: u32| {
            u16::try_from(symbol)
                .is_ok_and(|symbol| !states.actions(state, SymbolId(symbol)).is_empty())
        };
        let mut starts = self.after.get(&end).into_iter().flatten();
        let found = starts.find_map(|&start| {
            let tokens = self.at.get(&start)?.iter();
            let tokens = tokens.filter(|(_, symbol)| usable(*symbol));
            let &(end, symbol) = tokens.max_by_key(|(end, _)| (*end == start, *end))?;
            Some((symbol, start, end))
        });
        let at_end = || (u32::from(states.table.eof_symbol.0), self.end, self.end);
        found.or_else(|| (end >= self.end).then(at_end))
    }
}

/// The parse table with the states that Tree-sitter has.
struct States<'a> {
    table: &'a ParseTable,
    primary: &'a [u16],
    /// The states behind each primary state, if there are several.
    twins: HashMap<u16, SmallVec<[StateId; 4]>>,
}

impl<'a> States<'a> {
    fn new(table: &'a ParseTable, primary: &'a [u16]) -> Self {
        let mut twins: HashMap<u16, SmallVec<[StateId; 4]>> = HashMap::new();
        for (state, &first) in (0u16..).zip(primary) {
            if state != first {
                let twins = twins
                    .entry(first)
                    .or_insert_with(|| smallvec![StateId(first)]);
                twins.push(StateId(state));
            }
        }
        Self {
            table,
            primary,
            twins,
        }
    }

    fn primary(&self, state: StateId) -> u16 {
        let known = self.primary.get(usize::from(state.0));
        known.copied().unwrap_or(state.0)
    }

    /// The actions of a state, or those of a twin that has some. Twins never
    /// disagree, and Tree-sitter has one state with the actions of all.
    fn actions(&self, state: StateId, symbol: SymbolId) -> &'a [Action] {
        let own = self.table.actions(state, symbol);
        if !own.is_empty() {
            return own;
        }
        let twins = self.twins.get(&self.primary(state)).into_iter().flatten();
        let mut cells = twins.map(|twin| self.table.actions(*twin, symbol));
        cells.find(|cell| !cell.is_empty()).unwrap_or_default()
    }
}

struct Tree {
    key: NodeKey,
    children: SmallVec<[usize; 4]>,
    /// Dynamic precedence of the whole subtree.
    score: i32,
}

/// `StackNode`. Stacks share nodes, and a join adds links in place.
struct Node {
    state: StateId,
    end: u32,
    score: i32,
    links: SmallVec<[Link; 1]>,
}

#[derive(Clone, Copy)]
struct Link {
    below: usize,
    tree: usize,
}

/// `StackHead`. A stack that ended keeps its place until the token is done.
#[derive(Clone, Copy)]
struct Stack {
    node: usize,
    ended: bool,
}

/// One reduction's result: a base node and the children of each path to it.
type Slice = (usize, SmallVec<[SmallVec<[usize; 4]>; 1]>);

struct Replay<'a> {
    table: &'a ParseTable,
    states: States<'a>,
    /// Place of each rule's left side in the grammar.
    places: HashMap<SymbolId, usize>,
    tokens: Tokens,
    trees: Vec<Tree>,
    nodes: Vec<Node>,
    stacks: Vec<Stack>,
    finished: Option<usize>,
}

impl<'a> Replay<'a> {
    fn new(table: &'a ParseTable, primary_states: &'a [u16], tokens: Tokens) -> Self {
        let mut places = HashMap::new();
        for rule in &table.rules {
            let next = places.len();
            places.entry(rule.lhs).or_insert(next);
        }
        Self {
            table,
            states: States::new(table, primary_states),
            places,
            tokens,
            trees: Vec::new(),
            nodes: vec![Node {
                state: table.initial_state,
                end: 0,
                score: 0,
                links: SmallVec::new(),
            }],
            stacks: vec![Stack {
                node: 0,
                ended: false,
            }],
            finished: None,
        }
    }

    /// `ts_parser_parse`.
    fn run(&mut self) -> Option<usize> {
        let limit = MAX_TREES_PER_TOKEN.saturating_mul(self.tokens.count.saturating_add(1));
        let mut last = 0;
        while !self.stacks.is_empty() {
            let mut index = 0;
            while let Some(&stack) = self.stacks.get(index) {
                if !stack.ended {
                    self.advance(index)?;
                    if self.trees.len() > limit {
                        return None;
                    }
                    let end = self.nodes.get(self.stacks.get(index)?.node)?.end;
                    // The front stack goes on until it passes the others.
                    if end < last || (index == 0 && end == last) {
                        continue;
                    }
                    last = end;
                }
                index += 1;
            }
            self.condense()?;
        }
        self.finished
    }

    /// `ts_parser__advance`: read one token, after every reduction on it.
    fn advance(&mut self, index: usize) -> Option<()> {
        let node = self.nodes.get(self.stacks.get(index)?.node)?;
        let Some(token) = self.tokens.next(&self.states, node.state, node.end) else {
            self.stacks.get_mut(index)?.ended = true;
            return Some(());
        };
        let symbol = SymbolId(u16::try_from(token.0).ok()?);
        loop {
            let state = self.nodes.get(self.stacks.get(index)?.node)?.state;
            let (reductions, shift, accepts) = self.actions(state, symbol);
            if accepts {
                return self.accept(index);
            }
            let mut last = None;
            for rule in reductions {
                last = self.reduce(index, rule, token.1)?.or(last);
            }
            if let Some(target) = shift {
                let tree = self.tree(token, SmallVec::new(), 0);
                return self.push(index, tree, target);
            }
            // The stack of the last reduction takes this one's place.
            let Some(last) = last else {
                self.stacks.get_mut(index)?.ended = true;
                return Some(());
            };
            let stack = self.stacks.remove(last);
            *self.stacks.get_mut(index)? = stack;
        }
    }

    /// The actions of one cell in the order of Tree-sitter's tables: shorter
    /// reductions first, then the order of the rules, then the shift.
    fn actions(
        &self,
        state: StateId,
        symbol: SymbolId,
    ) -> (SmallVec<[RuleId; 2]>, Option<StateId>, bool) {
        let mut reductions: SmallVec<[RuleId; 2]> = SmallVec::new();
        let (mut shift, mut accepts) = (None, false);
        let mut pending: SmallVec<[&Action; 4]> = SmallVec::new();
        pending.extend(self.states.actions(state, symbol));
        while let Some(action) = pending.pop() {
            match action {
                Action::Shift(target) => shift = Some(*target),
                Action::Reduce(rule) => reductions.push(*rule),
                Action::Accept => accepts = true,
                Action::Fork(branches) => pending.extend(branches),
                _ => {}
            }
        }
        reductions.sort_unstable_by_key(|rule| {
            let syntax = self.table.rules.get(usize::from(rule.0));
            let place = syntax.map(|rule| (rule.rhs_len, self.places.get(&rule.lhs).copied()));
            (place, rule.0)
        });
        reductions.dedup();
        (reductions, shift, accepts)
    }

    fn tree(&mut self, key: NodeKey, children: SmallVec<[usize; 4]>, score: i32) -> usize {
        let score = children.iter().fold(score, |total, &child| {
            total.saturating_add(self.trees.get(child).map_or(0, |tree| tree.score))
        });
        self.trees.push(Tree {
            key,
            children,
            score,
        });
        self.trees.len() - 1
    }

    fn push(&mut self, index: usize, tree: usize, state: StateId) -> Option<()> {
        let below = self.stacks.get(index)?.node;
        let (under, added) = (self.nodes.get(below)?, self.trees.get(tree)?);
        let node = Node {
            state,
            end: under.end.max(added.key.2),
            score: under.score.saturating_add(added.score),
            links: smallvec![Link { below, tree }],
        };
        self.stacks.get_mut(index)?.node = self.nodes.len();
        self.nodes.push(node);
        Some(())
    }

    /// `ts_parser__reduce`. Returns the first stack it added, if any is left.
    fn reduce(&mut self, index: usize, rule: RuleId, at: u32) -> Option<Option<usize>> {
        let syntax = self.table.rules.get(usize::from(rule.0))?;
        let (lhs, length) = (syntax.lhs, usize::from(syntax.rhs_len));
        let scores = &self.table.dynamic_prec_by_rule;
        let score = scores.get(usize::from(rule.0)).copied().unwrap_or(0);
        let first = self.stacks.len();
        let ended = self.stacks.iter().filter(|stack| stack.ended).count();
        for (base, paths) in self.pop(self.stacks.get(index)?.node, length)? {
            let added = self.stacks.len();
            if added > MAX_STACKS + MAX_EXTRA_STACKS + ended {
                break;
            }
            let mut best = None;
            for children in paths {
                let span = match (children.first(), children.last()) {
                    (Some(&first), Some(&last)) => {
                        (self.trees.get(first)?.key.1, self.trees.get(last)?.key.2)
                    }
                    _ => (at, at),
                };
                let key = (u32::from(lhs.0), span.0, span.1);
                let tree = self.tree(key, children, i32::from(score));
                best = match best {
                    Some(known) if !self.replaces(known, tree)? => Some(known),
                    _ => Some(tree),
                };
            }
            let state = self.table.goto(self.nodes.get(base)?.state, lhs)?;
            self.stacks.push(Stack {
                node: base,
                ended: false,
            });
            self.push(added, best?, state)?;
            for known in (0..added).filter(|known| *known != index) {
                if self.join(known, added)? {
                    break;
                }
            }
        }
        Some((self.stacks.len() > first).then_some(first))
    }

    /// `stack__iter`: every path of `length` trees, in the order in which
    /// Tree-sitter finds them, grouped by the node below.
    fn pop(&self, node: usize, length: usize) -> Option<Vec<Slice>> {
        let mut slices: Vec<Slice> = Vec::new();
        let mut paths: Vec<(usize, SmallVec<[usize; 4]>)> = vec![(node, SmallVec::new())];
        for _ in 0..length {
            for index in 0..paths.len() {
                let (node, above) = paths.get(index)?.clone();
                let links = &self.nodes.get(node)?.links;
                // A path below the bottom of the stack cannot happen.
                let (first, others) = links.split_first()?;
                for link in others {
                    if paths.len() >= MAX_PATHS {
                        break;
                    }
                    let mut above = above.clone();
                    above.push(link.tree);
                    paths.push((link.below, above));
                }
                let path = paths.get_mut(index)?;
                path.0 = first.below;
                path.1.push(first.tree);
            }
        }
        for (base, mut children) in paths {
            children.reverse();
            match slices.iter_mut().find(|slice| slice.0 == base) {
                Some(slice) => slice.1.push(children),
                None => slices.push((base, smallvec![children])),
            }
        }
        Some(slices)
    }

    /// `ts_parser__select_tree` for trees without errors.
    fn replaces(&self, known: usize, other: usize) -> Option<bool> {
        let (left, right) = (self.trees.get(known)?, self.trees.get(other)?);
        if left.score != right.score {
            return Some(right.score > left.score);
        }
        // `ts_subtree_compare`.
        let mut pending = vec![(known, other)];
        while let Some((left, right)) = pending.pop() {
            if left == right {
                continue;
            }
            let (left, right) = (self.trees.get(left)?, self.trees.get(right)?);
            let order = (self.place(left).cmp(&self.place(right)))
                .then(left.children.len().cmp(&right.children.len()));
            if order.is_ne() {
                return Some(order == Ordering::Greater);
            }
            let children = left.children.iter().zip(&right.children).rev();
            pending.extend(children.map(|(&left, &right)| (left, right)));
        }
        Some(false)
    }

    /// Symbol numbers in Tree-sitter's order: tokens, then rules.
    fn place(&self, tree: &Tree) -> (Option<usize>, u32) {
        let symbol = u16::try_from(tree.key.0).ok().map(SymbolId);
        let place = symbol.and_then(|symbol| self.places.get(&symbol).copied());
        (place, tree.key.0)
    }

    fn accept(&mut self, index: usize) -> Option<()> {
        let stack = self.stacks.get_mut(index)?;
        stack.ended = true;
        let node = stack.node;
        for link in self.nodes.get(node)?.links.clone() {
            if match self.finished {
                Some(known) => self.replaces(known, link.tree)?,
                None => true,
            } {
                self.finished = Some(link.tree);
            }
        }
        Some(())
    }

    fn same_place(&self, left: usize, right: usize) -> Option<bool> {
        let (left, right) = (self.nodes.get(left)?, self.nodes.get(right)?);
        let same = self.states.primary(left.state) == self.states.primary(right.state);
        Some(same && left.end == right.end)
    }

    /// `ts_stack_merge`: join the later stack into the earlier one.
    fn join(&mut self, into: usize, from: usize) -> Option<bool> {
        let (left, right) = (*self.stacks.get(into)?, *self.stacks.get(from)?);
        if left.ended || right.ended || !self.same_place(left.node, right.node)? {
            return Some(false);
        }
        self.add_links(left.node, right.node)?;
        self.stacks.remove(from);
        Some(true)
    }

    /// `stack_node_add_link` for every link of `from`.
    fn add_links(&mut self, into: usize, from: usize) -> Option<()> {
        let mut pending: Vec<(usize, Link)> = Vec::new();
        let links = |nodes: &[Node], into, from: usize| {
            let links = nodes.get(from)?.links.iter().rev();
            Some(links.map(move |link| (into, *link)).collect::<Vec<_>>())
        };
        pending.extend(links(&self.nodes, into, from)?);
        'links: while let Some((into, link)) = pending.pop() {
            if link.below == into {
                continue;
            }
            let under = self.nodes.get(link.below)?.score;
            let score = under.saturating_add(self.trees.get(link.tree)?.score);
            for index in 0..self.nodes.get(into)?.links.len() {
                let known = *self.nodes.get(into)?.links.get(index)?;
                if !self.alike(known.tree, link.tree)? {
                    continue;
                }
                if known.below == link.below {
                    // The reading that came first stays, unless the other
                    // one has a higher score.
                    if self.trees.get(link.tree)?.score > self.trees.get(known.tree)?.score {
                        let node = self.nodes.get_mut(into)?;
                        node.links.get_mut(index)?.tree = link.tree;
                        node.score = score;
                    }
                    continue 'links;
                }
                if self.same_place(known.below, link.below)? {
                    pending.extend(links(&self.nodes, known.below, link.below)?);
                    let node = self.nodes.get_mut(into)?;
                    node.score = node.score.max(score);
                    continue 'links;
                }
            }
            let node = self.nodes.get_mut(into)?;
            if node.links.len() < MAX_LINKS {
                node.links.push(link);
                node.score = node.score.max(score);
            }
        }
        Some(())
    }

    /// `stack__subtree_is_equivalent`.
    fn alike(&self, left: usize, right: usize) -> Option<bool> {
        let (a, b) = (self.trees.get(left)?, self.trees.get(right)?);
        Some(left == right || (a.key == b.key && a.children.len() == b.children.len()))
    }

    /// `ts_parser__condense_stack`: drop ended stacks and join equal ones.
    fn condense(&mut self) -> Option<()> {
        self.stacks.retain(|stack| !stack.ended);
        let mut index = 0;
        'stacks: while let Some(stack) = self.stacks.get(index) {
            let score = self.nodes.get(stack.node)?.score;
            for earlier in 0..index {
                let known = self.nodes.get(self.stacks.get(earlier)?.node)?.score;
                if self.join(earlier, index)? {
                    continue 'stacks;
                }
                if score > known {
                    self.stacks.swap(earlier, index);
                }
            }
            index += 1;
        }
        self.stacks.truncate(MAX_STACKS);
        Some(())
    }

    /// The children of every node below `root`.
    fn children(&self, root: usize) -> Option<HashMap<NodeKey, Vec<NodeKey>>> {
        let mut children = HashMap::new();
        let mut pending = vec![root];
        while let Some(tree) = pending.pop() {
            let tree = self.trees.get(tree)?;
            if tree.children.is_empty() {
                continue;
            }
            let keys = tree
                .children
                .iter()
                .map(|&child| Some(self.trees.get(child)?.key));
            children.insert(tree.key, keys.collect::<Option<Vec<_>>>()?);
            pending.extend(&tree.children);
        }
        Some(children)
    }
}
