//! List the individual trees of a small packed forest.

use adze_glr_core::Forest;
use adze_ir::RuleId;
use std::collections::BTreeMap;

pub struct Tree<'f> {
    pub root: u32,
    forest: &'f Forest,
    /// Derivation of each visited node that has more than one.
    chosen: BTreeMap<u32, usize>,
}

impl Tree<'_> {
    pub fn children(&self, id: u32) -> &[u32] {
        match self.chosen.get(&id) {
            Some(&index) if index > 0 => &self.forest.later_derivations(id)[index - 1].0,
            _ => self.forest.view().best_children(id),
        }
    }

    #[allow(dead_code)]
    pub fn rule(&self, id: u32) -> Option<RuleId> {
        match self.chosen.get(&id) {
            Some(&index) if index > 0 => Some(self.forest.later_derivations(id)[index - 1].1),
            _ => self.forest.reduction_rule(id),
        }
    }

    /// The first reachable node whose derivation is still open.
    fn open_choice(&self) -> Option<u32> {
        let mut pending = vec![self.root];
        while let Some(id) = pending.pop() {
            if !self.chosen.contains_key(&id) && !self.forest.later_derivations(id).is_empty() {
                return Some(id);
            }
            pending.extend(self.children(id));
        }
        None
    }
}

/// Ambiguity can appear as several roots, as several derivations of one
/// node, or both. Callers should only pass forests with few trees.
pub fn trees(forest: &Forest) -> Vec<Tree<'_>> {
    let mut pending: Vec<_> = forest
        .view()
        .roots()
        .iter()
        .map(|&root| Tree {
            root,
            forest,
            chosen: BTreeMap::new(),
        })
        .collect();
    let mut complete = Vec::new();
    while let Some(tree) = pending.pop() {
        let Some(id) = tree.open_choice() else {
            complete.push(tree);
            continue;
        };
        for index in 0..=forest.later_derivations(id).len() {
            let mut chosen = tree.chosen.clone();
            chosen.insert(id, index);
            pending.push(Tree { chosen, ..tree });
        }
    }
    complete
}
