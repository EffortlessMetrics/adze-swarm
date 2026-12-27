//! Immutable sets of resolved leaves, ordered by the schema's public sort
//! key. A shared 4,096-token choice plus one different token per helper
//! must not allocate another 4,096-element vector for every helper.
//!
//! This is a compressed binary radix tree. Its keys are two kind bits and
//! the 16-bit symbol ID. Each fork separates two nonempty sets at their
//! highest differing bit, so merge, comparison, hashing and destruction
//! have depth at most 18, independent of grammar nesting. Only paths to
//! changed leaves need new nodes.

use super::target_sort_key;
use adze_ir::Symbol;
use std::rc::Rc;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct Targets(Option<Rc<Node>>);

#[derive(Debug, PartialEq, Eq, Hash)]
enum Node {
    Leaf(Symbol),
    Fork {
        first: u32,
        mask: u32,
        len: usize,
        low: Rc<Node>,
        high: Rc<Node>,
    },
}

impl Node {
    fn first(&self) -> u32 {
        match self {
            Self::Leaf(symbol) => {
                let (kind, id) = target_sort_key(symbol);
                (u32::from(kind) << 16) | u32::from(id)
            }
            Self::Fork { first, .. } => *first,
        }
    }
    fn mask(&self) -> u32 {
        match self {
            Self::Leaf(_) => 0,
            Self::Fork { mask, .. } => *mask,
        }
    }
    fn len(&self) -> usize {
        match self {
            Self::Leaf(_) => 1,
            Self::Fork { len, .. } => *len,
        }
    }
    fn fork(mask: u32, low: Rc<Self>, high: Rc<Self>) -> Rc<Self> {
        Rc::new(Self::Fork {
            first: low.first(),
            mask,
            len: low.len() + high.len(),
            low,
            high,
        })
    }

    fn union(a: &Rc<Self>, b: &Rc<Self>) -> Rc<Self> {
        if Rc::ptr_eq(a, b) {
            return Rc::clone(a);
        }
        let (wide, other) = if a.mask() >= b.mask() { (a, b) } else { (b, a) };
        let different = wide.first() ^ other.first();
        // A difference above both roots means their ranges are disjoint.
        if different != 0 {
            let split = 1u32 << different.ilog2();
            if split > wide.mask() {
                let (low, high) = if wide.first() < other.first() {
                    (wide, other)
                } else {
                    (other, wide)
                };
                return Self::fork(split, Rc::clone(low), Rc::clone(high));
            }
        }
        // Identical keys on two leaves. Otherwise the wider root is a
        // fork and both recursive calls below have strictly smaller masks.
        let Self::Fork {
            mask, low, high, ..
        } = wide.as_ref()
        else {
            return Rc::clone(wide);
        };
        let (left, right) = match other.as_ref() {
            Self::Fork {
                mask: m,
                low: l,
                high: h,
                ..
            } if m == mask => (Self::union(low, l), Self::union(high, h)),
            _ if other.first() & mask == 0 => (Self::union(low, other), Rc::clone(high)),
            _ => (Rc::clone(low), Self::union(high, other)),
        };
        if Rc::ptr_eq(&left, low) && Rc::ptr_eq(&right, high) {
            return Rc::clone(wide);
        }
        Self::fork(*mask, left, right)
    }
}

impl Targets {
    // Called only for terminal, nonterminal and external leaves.
    pub(super) fn leaf(symbol: &Symbol) -> Self {
        Self(Some(Rc::new(Node::Leaf(symbol.clone()))))
    }
    pub(super) fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |root| root.len())
    }
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_none()
    }
    pub(super) fn extend(&mut self, other: Self) {
        if let Some(right) = other.0 {
            self.0 = Some(match &self.0 {
                None => right,
                Some(left) => Node::union(left, &right),
            });
        }
    }
    pub(super) fn to_vec(&self) -> Vec<Symbol> {
        let mut symbols = Vec::with_capacity(self.len());
        let mut stack = Vec::new();
        if let Some(root) = &self.0 {
            stack.push(root);
        }
        while let Some(node) = stack.pop() {
            match node.as_ref() {
                Node::Leaf(s) => symbols.push(s.clone()),
                Node::Fork { low, high, .. } => stack.extend([high, low]),
            }
        }
        symbols
    }
    #[cfg(test)]
    pub(super) fn storage<'a>(sets: impl Iterator<Item = &'a Self>) -> usize {
        let mut seen = std::collections::HashSet::new();
        let mut todo = sets.filter_map(|s| s.0.as_ref()).collect::<Vec<_>>();
        while let Some(node) = todo.pop() {
            if seen.insert(Rc::as_ptr(node))
                && let Node::Fork { low, high, .. } = node.as_ref()
            {
                todo.extend([low, high]);
            }
        }
        seen.len()
    }
}

/// Canonicalize only the completed sets selected for memoization, never
/// intermediate union results. Distinct supersets can share the same
/// interior even when two interleaved choices built it independently.
#[derive(Default)]
pub(super) struct TargetPool {
    nodes: std::collections::HashSet<Rc<Node>>,
}

impl TargetPool {
    // Return the logical cost of a new target set, or zero when the
    // entire set was available as another cached set or one of its parts.
    pub(super) fn share(&mut self, set: &mut Targets) -> usize {
        let Some(root) = &mut set.0 else {
            return 0;
        };
        let before = self.nodes.len();
        *root = self.canonical(root);
        if self.nodes.len() == before {
            0
        } else {
            root.len()
        }
    }

    fn canonical(&mut self, node: &Rc<Node>) -> Rc<Node> {
        if let Some(known) = self.nodes.get(node) {
            return Rc::clone(known);
        }
        let mut shared = Rc::clone(node);
        if let Node::Fork {
            mask, low, high, ..
        } = node.as_ref()
        {
            let left = self.canonical(low);
            let right = self.canonical(high);
            if !Rc::ptr_eq(low, &left) || !Rc::ptr_eq(high, &right) {
                shared = Node::fork(*mask, left, right);
            }
        }
        self.nodes.insert(Rc::clone(&shared));
        shared
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::SymbolId;

    #[test]
    fn monotone_and_interleaved_unions_span_the_full_id_domain() {
        let mut even = Targets::default();
        let mut odd = Targets::default();
        let mut ordered = Targets::default();
        for id in 0..=u16::MAX {
            let item = Targets::leaf(&Symbol::Terminal(SymbolId(id)));
            ordered.extend(item.clone());
            if id % 2 == 0 {
                even.extend(item);
            } else {
                odd.extend(item);
            }
        }
        let original = even.clone();
        even.extend(odd);
        assert_eq!(even, ordered);
        assert_eq!(original.len(), 32_768);
        let all = even.to_vec();
        assert_eq!(all.len(), 65_536);
        for (id, symbol) in (0..=u16::MAX).zip(all) {
            assert_eq!(symbol, Symbol::Terminal(SymbolId(id)));
        }
    }

    #[test]
    fn unions_match_independent_leaf_order_for_overlapping_and_disjoint_sets() {
        let mut sets = vec![Targets::default(); 6];
        let mut want = Vec::new();
        for make in [Symbol::Terminal, Symbol::NonTerminal, Symbol::External] {
            for id in [
                0,
                1,
                2,
                3,
                7,
                255,
                256,
                511,
                997,
                0x7fff,
                0x8000,
                0xfffe,
                u16::MAX,
            ] {
                let item = make(SymbolId(id));
                want.push(item.clone());
                let i = usize::from(id) % sets.len();
                sets[i].extend(Targets::leaf(&item));
                sets[usize::from(id & 3)].extend(Targets::leaf(&item));
            }
        }
        let mut forward = Targets::default();
        let mut reverse = Targets::default();
        for set in &sets {
            forward.extend(set.clone());
        }
        for set in sets.into_iter().rev() {
            reverse.extend(set);
        }
        assert_eq!(forward, reverse);
        assert_eq!(forward.to_vec(), want);
        assert_eq!(forward.len(), want.len());
        let mut superset = forward.clone();
        superset.extend(reverse);
        assert_eq!(
            Targets::storage([&forward, &superset].into_iter()),
            2 * want.len() - 1
        );
    }
}
