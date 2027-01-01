//! Tell for which supertypes a node stands in its place.
//!
//! The GLR parser keeps the node of every hidden rule, so the supertype is one
//! of those around the node. `adze-engine` also has them all. The LR parser leaves out the node of a hidden rule
//! that has a single child, and its tree does not say whether a name was read as
//! an expression or a type. The rules of the parent do: they name what each
//! place holds, and the hidden rules between that symbol and the node.
use super::{AdzeDocument, AdzeNode, NodeId};
use adze_ir::SymbolId;
use std::collections::{HashMap, HashSet};

/// One form of a rule.
#[derive(Clone, Debug)]
pub(super) struct Form {
    pub(super) parts: Vec<SymbolId>,
    /// The fields, each with the place of its part.
    pub(super) fields: Vec<(usize, &'static str)>,
}

impl Form {
    /// Whether the part at `place` can have this label. Some parts have their
    /// field further inside, so only another label speaks against it.
    fn admits(&self, place: usize, label: Option<&str>) -> bool {
        let Some(label) = label else {
            return true;
        };
        let mut here = (self.fields.iter()).filter(|(position, _)| *position == place);
        here.clone().next().is_none() || here.any(|(_, name)| *name == label)
    }
}

/// The right-hand sides of each rule that the generated program lists, and what
/// surrounds each supertype.
#[derive(Clone, Debug, Default)]
pub(super) struct SupertypeIndex {
    rules: HashMap<SymbolId, Vec<Form>>,
    supertypes: HashMap<SymbolId, Surroundings>,
}

/// The symbols that a chain of hidden rules with one part connects with a
/// supertype.
#[derive(Clone, Debug, Default)]
struct Surroundings {
    /// The supertype itself and all that can stand for it.
    above: HashSet<SymbolId>,
    /// All that the supertype can stand for.
    below: HashSet<SymbolId>,
}

/// Every symbol that `next` reaches from `start`, without `start` itself unless
/// a cycle leads back to it.
fn reached(start: SymbolId, next: &HashMap<SymbolId, Vec<SymbolId>>) -> HashSet<SymbolId> {
    let mut found = HashSet::new();
    let mut pending = vec![start];
    while let Some(symbol) = pending.pop() {
        for &symbol in next.get(&symbol).into_iter().flatten() {
            if found.insert(symbol) {
                pending.push(symbol);
            }
        }
    }
    found
}

impl SupertypeIndex {
    pub(super) fn new(
        document: &AdzeDocument,
        rules: impl Iterator<Item = (SymbolId, Vec<Form>)>,
    ) -> Self {
        let language = document.language();
        let rules: HashMap<_, _> = rules.collect();
        let mut down: HashMap<_, Vec<_>> = HashMap::new();
        let mut up: HashMap<_, Vec<_>> = HashMap::new();
        for (&owner, rules) in &rules {
            if language.symbol(owner).is_none_or(|kind| kind.is_visible()) {
                continue;
            }
            for rule in rules {
                if let [only] = rule.parts.as_slice() {
                    down.entry(owner).or_default().push(*only);
                    up.entry(*only).or_default().push(owner);
                }
            }
        }
        let supertypes = language
            .symbols()
            .iter()
            .filter(|kind| kind.is_supertype() && !kind.is_visible())
            .map(|kind| {
                let id = kind.symbol_id();
                let mut above = reached(id, &up);
                above.insert(id);
                let below = reached(id, &down);
                (id, Surroundings { above, below })
            })
            .collect();
        Self { rules, supertypes }
    }

    /// Whether `actual` can be all that is left of `expected`.
    fn fits(&self, document: &AdzeDocument, expected: SymbolId, actual: SymbolId) -> bool {
        if expected == actual {
            return true;
        }
        let mut seen = HashSet::new();
        let mut pending = vec![expected];
        while let Some(symbol) = pending.pop() {
            let kind = document.language().symbol(symbol);
            if kind.is_none_or(|kind| kind.is_visible()) || !seen.insert(symbol) {
                continue;
            }
            for rule in self.rules.get(&symbol).into_iter().flatten() {
                match rule.parts.as_slice() {
                    [only] if *only == actual => return true,
                    [only] => pending.push(*only),
                    _ => {}
                }
            }
        }
        false
    }

    /// Whether `node` stands for `supertype` below its parent `owner`. `None`
    /// if no rule of the parent explains its children.
    fn stands_below(
        &self,
        document: &AdzeDocument,
        owner: AdzeNode<'_>,
        node: AdzeNode<'_>,
        supertype: &Surroundings,
    ) -> Option<bool> {
        let rules = self.rules.get(&owner.grammar_id())?;
        let mut children = Vec::new();
        let mut place = None;
        for index in 0..owner.child_count() {
            let child = owner.child(index)?;
            if child.is_extra() {
                continue;
            }
            if child.node_id() == node.node_id() {
                place = Some(children.len());
            }
            children.push(child.grammar_id());
        }
        let place = place?;
        let mut explained = None;
        for rule in rules {
            let Some(expected) = rule.parts.get(place) else {
                continue;
            };
            let stands =
                supertype.above.contains(expected) && supertype.below.contains(&node.grammar_id());
            // One rule in which it does is enough.
            if (explained.is_none() || stands)
                && rule.parts.len() == children.len()
                && rule.admits(place, node.field_name())
                && rule
                    .parts
                    .iter()
                    .zip(&children)
                    .all(|(expected, actual)| self.fits(document, *expected, *actual))
            {
                explained = Some(stands);
                if stands {
                    break;
                }
            }
        }
        explained
    }
}

impl AdzeDocument {
    /// Whether the node stands for this hidden supertype in its place. `None`
    /// if the document does not know.
    pub(crate) fn stands_for(&self, node: NodeId, supertype: SymbolId) -> Option<bool> {
        // A kind can also have others beside it that share its name.
        if !self.language().symbol(supertype)?.is_supertype() {
            return None;
        }
        let mut node = self.tree().node(node)?;
        if node.is_extra() {
            return Some(false);
        }
        let engine = self.engine();
        #[cfg(all(feature = "pure-rust", feature = "glr"))]
        let knows_all = engine.is_some() || self.snapshot.keeps_hidden;
        #[cfg(not(all(feature = "pure-rust", feature = "glr")))]
        let knows_all = engine.is_some();
        if knows_all {
            let is_alone = |node: AdzeNode<'_>| {
                engine.is_some_and(|engine| engine.is_alone_in(node.node_id(), supertype))
            };
            if is_alone(node) {
                return Some(true);
            }
            while let Some(parent) = node.parent()
                && self.language().hides(parent.record())
            {
                if parent.grammar_id() == supertype || is_alone(parent) {
                    return Some(true);
                }
                node = parent;
            }
            return Some(false);
        }
        let index = self.supertype_index()?;
        let around = index.supertypes.get(&supertype)?;
        // Hidden rules with several parts keep their nodes. A supertype above
        // them still counts, up to the parent that the tree shows.
        loop {
            let parent = node.parent()?;
            if parent.is_error() {
                return None;
            }
            let hidden = self.language().hides(parent.record());
            if hidden && parent.grammar_id() == supertype {
                return Some(true);
            }
            if index.stands_below(self, parent, node, around)? {
                return Some(true);
            }
            if !hidden {
                return Some(false);
            }
            node = parent;
        }
    }
}
