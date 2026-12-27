//! Stack-independent walks of user-supplied composite symbols. A grammar is
//! copied for borrowed analysis and for the normalization rollback snapshot,
//! so replacing just the validation walks would leave both paths recursive.
use super::Symbol;
use std::num::Saturating;
use std::slice;

fn children(symbol: &Symbol) -> &[Symbol] {
    match symbol {
        Symbol::Optional(child) | Symbol::Repeat(child) | Symbol::RepeatOne(child) => {
            slice::from_ref(child.as_ref())
        }
        Symbol::Sequence(items) | Symbol::Choice(items) => items,
        Symbol::Terminal(_) | Symbol::NonTerminal(_) | Symbol::External(_) | Symbol::Epsilon => &[],
    }
}

// Preserve the original left-to-right order of diagnostics. Save only
// pending siblings, so unary chains and flat RHSs need no work allocation.
// Only sizing cares about copies. Each RepeatOne copies its child into
// both the base production and the recursive production on the next pass.
fn entries(
    root: &Symbol,
    expand: fn(&Symbol) -> &[Symbol],
) -> impl Iterator<Item = (&Symbol, Saturating<usize>)> {
    let mut parents = Vec::new();
    let mut siblings = slice::from_ref(root).iter();
    let mut copies = Saturating(1);
    std::iter::from_fn(move || {
        loop {
            if let Some(symbol) = siblings.next() {
                let current = copies;
                let nested = expand(symbol);
                if !nested.is_empty() {
                    if !siblings.as_slice().is_empty() {
                        parents.push((siblings.clone(), copies));
                    }
                    siblings = nested.iter();
                    if matches!(symbol, Symbol::RepeatOne(_)) {
                        copies *= Saturating(2);
                    }
                }
                return Some((symbol, current));
            }
            (siblings, copies) = parents.pop()?;
        }
    })
}

pub(super) fn walk(root: &Symbol) -> impl Iterator<Item = &Symbol> {
    entries(root, children).map(|(s, _)| s)
}

// A preorder traversal with each node's arity fixes every child boundary.
// Check a retained tree without cloning or recursively comparing its value.
pub(super) fn same_tree(left: &Symbol, right: &Symbol) -> bool {
    fn key(node: &Symbol) -> (std::mem::Discriminant<Symbol>, usize) {
        let value = match node {
            Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => {
                usize::from(id.0)
            }
            _ => children(node).len(),
        };
        (std::mem::discriminant(node), value)
    }
    walk(left).map(key).eq(walk(right).map(key))
}

// Sequences flatten. All other composites occupy one child position.
pub(super) fn sequence_width(root: &Symbol) -> usize {
    entries(root, |symbol| match symbol {
        Symbol::Sequence(items) => items,
        _ => &[],
    })
    .filter(|(s, _)| !matches!(s, Symbol::Sequence(_)))
    .count()
}

// Compute both counts from one traversal. Saturation remains exact over
// the entire admissible u16 range, including sums over multiple rules.
pub(super) fn demand<'a>(
    symbols: impl Iterator<Item = &'a Symbol>,
) -> (Saturating<usize>, Saturating<usize>) {
    let mut helpers = Saturating(0);
    let mut productions = Saturating(0);
    for (symbol, copies) in symbols.flat_map(|root| entries(root, children)) {
        let count = match symbol {
            Symbol::Optional(_) | Symbol::Repeat(_) | Symbol::RepeatOne(_) => 2,
            Symbol::Choice(choices) => choices.len(),
            _ => continue,
        };
        helpers += copies;
        productions += copies * Saturating(count);
    }
    (helpers, productions)
}

// Peeling one owned layer at a time also releases every Box and Vec.
// Implementing Drop on Symbol would break callers that move its payload.
pub(super) fn discard(roots: impl IntoIterator<Item = Symbol>) {
    let mut pending = Vec::new();
    for root in roots {
        pending.push(root);
        while let Some(symbol) = pending.pop() {
            match symbol {
                Symbol::Optional(item) | Symbol::Repeat(item) | Symbol::RepeatOne(item) => {
                    pending.push(*item);
                }
                Symbol::Sequence(items) | Symbol::Choice(items) => pending.extend(items),
                Symbol::Terminal(_)
                | Symbol::NonTerminal(_)
                | Symbol::External(_)
                | Symbol::Epsilon => {}
            }
        }
    }
}

impl Clone for Symbol {
    fn clone(&self) -> Self {
        use Symbol::*;

        enum Parent<'a> {
            Unary(fn(Box<Symbol>) -> Symbol),
            Group(
                fn(Vec<Symbol>) -> Symbol,
                Vec<Symbol>,
                slice::Iter<'a, Symbol>,
            ),
        }

        let mut parents = Vec::new();
        let mut current = self;
        'descend: loop {
            let mut copy = match current {
                Terminal(id) => Terminal(*id),
                NonTerminal(id) => NonTerminal(*id),
                External(id) => External(*id),
                Epsilon => Epsilon,
                Optional(item) | Repeat(item) | RepeatOne(item) => {
                    let wrap = match current {
                        Optional(_) => Optional,
                        Repeat(_) => Repeat,
                        _ => RepeatOne,
                    };
                    parents.push(Parent::Unary(wrap));
                    current = item;
                    continue;
                }
                Choice(items) | Sequence(items) => {
                    let wrap: fn(Vec<Symbol>) -> Symbol = if matches!(current, Choice(_)) {
                        Choice
                    } else {
                        Sequence
                    };
                    if let Some((first, rest)) = items.split_first() {
                        parents.push(Parent::Group(
                            wrap,
                            Vec::with_capacity(items.len()),
                            rest.iter(),
                        ));
                        current = first;
                        continue;
                    }
                    wrap(Vec::new())
                }
            };
            while let Some(parent) = parents.pop() {
                copy = match parent {
                    Parent::Unary(wrap) => wrap(Box::new(copy)),
                    Parent::Group(wrap, mut items, mut rest) => {
                        items.push(copy);
                        if let Some(next) = rest.next() {
                            parents.push(Parent::Group(wrap, items, rest));
                            current = next;
                            continue 'descend;
                        }
                        wrap(items)
                    }
                };
            }
            return copy;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SymbolId;
    use Symbol::*;

    #[test]
    fn demand_restores_the_outer_copy_count_after_each_branch() {
        // RepeatOne costs one helper and two productions. Each of its two
        // copies contributes three helpers and seven productions. The last
        // sibling is outside RepeatOne and contributes one helper and two.
        let source = Sequence(vec![
            RepeatOne(Box::new(Sequence(vec![
                Optional(Box::new(Terminal(SymbolId(1)))),
                Choice(vec![
                    Epsilon,
                    Repeat(Box::new(External(SymbolId(2)))),
                    Sequence(vec![]),
                ]),
            ]))),
            Optional(Box::new(NonTerminal(SymbolId(3)))),
        ]);
        assert_eq!(
            demand(std::iter::once(&source)),
            (Saturating(8), Saturating(18))
        );
        assert_eq!(sequence_width(&source), 2);
        assert_eq!(source.clone(), source);
        assert_eq!(
            walk(&source)
                .filter_map(|s| match s {
                    Terminal(id) | NonTerminal(id) | External(id) => Some(id.0),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [1, 2, 3]
        );
    }
}
