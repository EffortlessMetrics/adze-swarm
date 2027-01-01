//! Says where a text does not fit its grammar, and what would.
//!
//! The parser keeps no record of this. But the nodes in front of a mistake lead
//! through the parse table to the state in which the parser was, and the table
//! says which tokens would have been right there.

use super::{Level, Node, Shape, Stop, Tree};
use crate::abi::*;
use crate::language::Lang;

/// The text that did not fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// A token that cannot stand here.
    Token(TSSymbol),
    /// Text that is no token.
    Text,
    /// The text ends here.
    End,
}

/// One mistake, for an `ERROR` node or a missing token.
#[derive(Clone, Debug)]
pub struct Mistake<'t> {
    /// The node that stands for the mistake.
    pub node: Node<'t>,
    /// The first byte that does not fit.
    pub start: usize,
    /// The end of the token there, or the same byte.
    pub end: usize,
    /// What is there.
    pub found: Found,
    /// The tokens that could be there. Those that fit anywhere are left out.
    pub expected: Vec<TSSymbol>,
}

/// How many reductions to follow for one token. Tables lead to a shift or a
/// refusal long before.
const STEPS: usize = 4096;
/// How many readings of the text in an `ERROR` node to follow.
const READINGS: usize = 16;

/// Parse stacks that share their lower parts. Each state knows the one below it,
/// so a step takes the same time on a high stack as on a low one.
struct Stacks<'a, 't> {
    /// The states in front of the mistake, from below.
    base: &'a [Entry<'t>],
    /// The states above those, each with the stack below it.
    own: Vec<(TSStateId, Stack)>,
}

/// The height of a stack for the states in front of the mistake. Further
/// numbers stand for the other states, in the order in which they came.
type Stack = usize;

impl Stacks<'_, '_> {
    /// The state on the top, and the stack below it.
    fn split(&self, stack: Stack) -> Option<(TSStateId, Stack)> {
        let index = stack.checked_sub(1)?;
        match index.checked_sub(self.base.len()) {
            Some(index) => self.own.get(index).copied(),
            None => self.base.get(index).map(|entry| (entry.state, index)),
        }
    }

    fn top(&self, stack: Stack) -> Option<TSStateId> {
        self.split(stack).map(|(state, _)| state)
    }

    fn pop(&self, mut stack: Stack, count: usize) -> Stack {
        for _ in 0..count {
            stack = self.split(stack).map_or(0, |(_, below)| below);
        }
        stack
    }

    fn push(&mut self, stack: Stack, state: TSStateId) -> Stack {
        self.own.push((state, stack));
        self.base.len() + self.own.len()
    }

    /// The stacks behind a token, for each way to read it. The result is empty
    /// if the token does not fit.
    fn shift(&mut self, language: Lang, from: &[Stack], symbol: TSSymbol) -> Vec<Stack> {
        let mut done = Vec::new();
        if symbol >= SYM_ERROR_REPEAT {
            return done;
        }
        let mut open = from.to_vec();
        let mut steps = STEPS;
        while let Some(stack) = open.pop() {
            let Some(state) = self.top(stack) else {
                continue;
            };
            for action in language.table_entry(state, symbol).as_slice() {
                if steps == 0 || done.len() == READINGS {
                    return done;
                }
                steps -= 1;
                // SAFETY: the kind says which action this is.
                unsafe {
                    match action.kind {
                        ACTION_SHIFT if action.shift.extra => done.push(stack),
                        ACTION_SHIFT if !action.shift.repetition => {
                            done.push(self.push(stack, action.shift.state));
                        }
                        ACTION_ACCEPT => done.push(stack),
                        ACTION_REDUCE => {
                            let below = self.pop(stack, usize::from(action.reduce.child_count));
                            let state = (self.top(below)).map_or(0, |state| {
                                language.next_state(state, action.reduce.symbol)
                            });
                            if state != 0 {
                                open.push(self.push(below, state));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        done
    }

    /// Whether the token fits behind this stack.
    fn fits(&mut self, language: Lang, stack: Stack, symbol: TSSymbol) -> bool {
        let known = self.own.len();
        let fits = !self.shift(language, &[stack], symbol).is_empty();
        self.own.truncate(known);
        fits
    }
}

/// A state on the stack.
#[derive(Clone, Copy)]
struct Entry<'t> {
    state: TSStateId,
    /// The symbol that led to it.
    symbol: TSSymbol,
    /// The node whose end led to it.
    node: Option<Node<'t>>,
    /// Whether the node goes on with the repetition that led to this state.
    goes_on: bool,
}

/// The first state of every language.
const START: TSStateId = 1;

impl Tree {
    /// How many mistakes there are.
    #[must_use]
    pub fn mistake_count(&self) -> usize {
        let mut count = 0;
        let mut open = vec![self.root()];
        while let Some(node) = open.pop() {
            if node.is_error() || node.is_missing() {
                count += 1;
            } else if node.has_error() {
                open.extend(Level::new(node, 0));
            }
        }
        count
    }

    /// The mistakes in the order of the text. An `ERROR` node with others in it
    /// counts once.
    ///
    /// This asks `stop` between its steps, and ends early with only some of
    /// them once that says so.
    #[must_use]
    pub fn mistakes(&self, stop: Stop) -> Vec<Mistake<'_>> {
        let language = self.language();
        let mut found = Vec::new();
        let mut stack = vec![Entry {
            state: START,
            symbol: SYM_END,
            node: None,
            goes_on: false,
        }];
        let root = self.root();
        if root.is_error() {
            found.push(describe(language, &mut stack, stop, root));
            return found;
        }
        // For each node on the way: its children, and the stack in front of it.
        let mut open = vec![(root, Level::new(root, 0), 1)];
        while let Some((parent, children, height)) = open.last_mut() {
            if stop() {
                break;
            }
            let Some(child) = children.next() else {
                let (parent, height) = (*parent, *height);
                open.pop();
                stack.truncate(height);
                // No state changes for an extra.
                if !parent.is_extra() {
                    push(language, &mut stack, parent);
                }
                continue;
            };
            if child.is_error() {
                found.push(describe(language, &mut stack, stop, child));
            } else if child.is_missing() {
                found.push(describe(language, &mut stack, stop, child));
                push(language, &mut stack, child);
            } else if child.has_error() && !child.is_token() {
                open.push((child, Level::new(child, 0), stack.len()));
            } else if !child.is_extra() {
                push(language, &mut stack, child);
            }
        }
        found
    }

    /// The first token behind this byte that can not stand anywhere.
    fn token_from(&self, byte: usize, stop: Stop) -> Option<Node<'_>> {
        let mut open = vec![Level::new(self.root(), 0)];
        while let Some(level) = open.last_mut().filter(|_| !stop()) {
            match level.next() {
                None => {
                    open.pop();
                }
                Some(node) if node.end_byte() <= byte || node.is_missing() => {}
                Some(node) if node.is_extra() && !node.is_error() => {}
                Some(node) if !node.is_token() => open.push(Level::new(node, 0)),
                Some(node) if node.symbol() == SYM_END => {}
                Some(node) => return Some(node),
            }
        }
        None
    }
}

/// The state behind a node.
fn push<'t>(language: Lang, stack: &mut Vec<Entry<'t>>, node: Node<'t>) {
    let Some(top) = stack.last_mut() else {
        return;
    };
    let symbol = node.symbol();
    // The parser joins two parts of a repetition at once. In the tree they can
    // be anywhere, since a repetition is balanced in the end.
    let is_repetition =
        u32::from(symbol) >= language.token_count() && !language.symbol_metadata(symbol).visible;
    if is_repetition && top.symbol == symbol {
        top.node = Some(node);
        top.goes_on = true;
        return;
    }
    let state = language.next_state(top.state, symbol);
    stack.push(Entry {
        state,
        symbol,
        node: Some(node),
        goes_on: false,
    });
}

/// Take back what the parser did with the tokens in front only because it had
/// seen the next one. Returns the entries that are gone, the top one first.
fn reopen<'t>(language: Lang, stack: &mut Vec<Entry<'t>>, stop: Stop) -> Vec<Entry<'t>> {
    let mut height = stack.len();
    let mut gone = Vec::new();
    while let Some(&top) = stack.last()
        && let Some(node) = top.node
        && !stop()
    {
        if node.is_token() && u32::from(node.symbol()) < language.token_count() {
            break;
        }
        stack.pop();
        if stack.len() < height {
            height = stack.len();
            gone.push(top);
        }
        if top.goes_on {
            stack.push(Entry {
                node: None,
                goes_on: false,
                ..top
            });
        }
        for child in Level::new(node, 0).filter(|child| !child.is_extra()) {
            push(language, stack, child);
        }
    }
    gone
}

fn describe<'t>(
    language: Lang,
    stack: &mut Vec<Entry<'t>>,
    stop: Stop,
    node: Node<'t>,
) -> Mistake<'t> {
    let height = stack.len();
    let gone = reopen(language, stack, stop);
    let mut stacks = Stacks {
        base: stack.as_slice(),
        own: Vec::new(),
    };
    let mut readings = vec![stack.len()];
    let mut wrong = None;
    if node.is_error() {
        for token in tokens(node) {
            let next = stacks.shift(language, &readings, token.symbol());
            if next.is_empty() || stop() {
                wrong = Some(token);
                break;
            }
            readings = next;
        }
    }
    let behind = if node.is_error() {
        node.end_byte()
    } else {
        node.start_byte()
    };
    let wrong = wrong.or_else(|| node.tree().token_from(behind, stop));
    let mut expected = Vec::new();
    for &reading in &readings {
        let Some(state) = stacks.top(reading) else {
            continue;
        };
        language.for_each_in_state(state, |symbol, _| {
            if u32::from(symbol) < language.token_count()
                && !expected.contains(&symbol)
                && !stop()
                && stacks.fits(language, reading, symbol)
                && !is_extra_in(language, state, symbol)
            {
                expected.push(symbol);
            }
        });
    }
    expected.sort_unstable();
    let text_end = node.tree().root().end_byte();
    let mistake = Mistake {
        node,
        start: wrong.map_or(text_end, Node::start_byte),
        end: wrong.map_or(text_end, Node::end_byte),
        found: match wrong {
            None => Found::End,
            // A token without text that a scanner gives behind the last byte.
            Some(token) if token.start_byte() >= text_end => Found::End,
            Some(token) if token.is_error() => Found::Text,
            Some(token) => Found::Token(token.symbol()),
        },
        expected,
    };
    stack.truncate(height - gone.len());
    stack.extend(gone.into_iter().rev());
    mistake
}

/// The tokens in a node, without those that fit anywhere.
fn tokens(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut open = vec![Level::new(node, 0)];
    std::iter::from_fn(move || {
        loop {
            let Some(node) = open.last_mut()?.next() else {
                open.pop();
                continue;
            };
            if Shape::Rules.drops(*node.place) || node.is_extra() && !node.is_error() {
                continue;
            }
            if node.is_token() {
                return Some(node);
            }
            open.push(Level::new(node, 0));
        }
    })
}

fn is_extra_in(language: Lang, state: TSStateId, symbol: TSSymbol) -> bool {
    let actions = language.table_entry(state, symbol).as_slice();
    // SAFETY: the kind says that this is a shift.
    (actions.iter()).any(|action| unsafe { action.kind == ACTION_SHIFT && action.shift.extra })
}
