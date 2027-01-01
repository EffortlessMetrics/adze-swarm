//! Turn a packed driver forest into selected and alternative subtrees.
//!
//! The driver shares equal stacks, so one forest node can have several
//! derivations and a forest can hold exponentially many trees. Error cost,
//! dynamic precedence and the structural key all compose from children, so
//! the best tree of a node uses the best tree of each child. Selection visits
//! each derivation once instead of listing every tree.

use super::tree_sitter_order::{Fit, PrimaryStates, TreeSitterOrder, node_key};
use super::*;
use adze_ir::RuleId;
use smallvec::SmallVec;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// Totals over one complete subtree.
#[derive(Clone, Copy, Default)]
pub(super) struct ForestStats {
    pub(super) in_error: bool,
    pub(super) cost: usize,
    pub(super) node_count: usize,
    /// Dynamic precedence before the tree saturates it. A saturated sum
    /// could tie parents whose children do not tie.
    score: i64,
    /// Some edge below shows a display alias.
    aliased: bool,
}

#[derive(Clone)]
pub(super) struct Built {
    pub(super) tree: Arc<Subtree>,
    pub(super) stats: ForestStats,
}

impl Built {
    /// Selection order: a complete root, then the cleanest parse, then the
    /// highest signed score, then the stable structural key. Also return
    /// which of these separated the trees, or `None` for equal trees.
    pub(super) fn contest(&self, other: &Self) -> (Ordering, Option<SelectionReason>) {
        self.contest_in(other, false)
    }

    /// As [`Self::contest`], for trees inside a larger one. `aliases_follow`
    /// says whether the larger tree has a display alias after this subtree.
    fn contest_in(
        &self,
        other: &Self,
        aliases_follow: bool,
    ) -> (Ordering, Option<SelectionReason>) {
        let recovery = |built: &Self| {
            (
                built.tree.node.is_error,
                built.stats.in_error,
                built.stats.cost,
            )
        };
        let order = recovery(self).cmp(&recovery(other));
        if order.is_ne() {
            return (order, Some(SelectionReason::ErrorCost));
        }
        let order = other.stats.score.cmp(&self.stats.score);
        if order.is_ne() {
            return (order, Some(SelectionReason::DynamicPrecedence));
        }
        let order = compare_subtrees(&self.tree, &other.tree, aliases_follow);
        let reason = order
            .is_ne()
            .then_some(SelectionReason::StableStructuralTieBreak);
        (order, reason)
    }
}

/// The closest contest decides which reason a summary reports.
pub(super) fn closer_reason(
    left: Option<SelectionReason>,
    right: Option<SelectionReason>,
) -> Option<SelectionReason> {
    let closeness = |reason: Option<SelectionReason>| match reason {
        Some(SelectionReason::StableStructuralTieBreak | SelectionReason::TreeSitterOrder) => 3,
        Some(SelectionReason::DynamicPrecedence) => 2,
        Some(SelectionReason::ErrorCost | SelectionReason::SingleParse) => 1,
        None => 0,
    };
    if closeness(right) > closeness(left) {
        right
    } else {
        left
    }
}

/// For each state, the first one that Tree-sitter would not tell apart, and how
/// many trees on top of the stack still count there. `None` unless the grammar was imported from Tree-sitter.
pub(super) fn primary_states(language: &TSLanguage, table: &ParseTable) -> Option<PrimaryStates> {
    if !language.is_imported()
        || language.primary_state_ids.is_null()
        || usize::try_from(language.state_count) != Ok(table.state_count)
    {
        return None;
    }
    let sets = 1 + usize::from(language.has_counted_trees());
    // SAFETY: a generated language has one primary state per state, and a
    // second number for each if it says so.
    let states =
        unsafe { std::slice::from_raw_parts(language.primary_state_ids, sets * table.state_count) };
    let (first, counted) = states.split_at(table.state_count);
    Some(PrimaryStates { first, counted })
}

fn skipped(forest: &Forest, id: u32) -> bool {
    let view = forest.view();
    view.kind(id) == u32::from(ERROR_SYMBOL.0) || view.error_meta(id).is_error
}

/// Children and rule of one derivation.
type Derivation<'a> = (&'a [u32], Option<RuleId>);

/// The best tree of a node in one context.
struct Choice<'a> {
    best: Built,
    /// The closest contest among the choices inside the best tree. Any tree
    /// that ties with it first differs at one of those choices, where the
    /// two derivations also tie.
    reason: Option<SelectionReason>,
    /// The best derivation comes first. No two project the same trees.
    derivations: SmallVec<[Derivation<'a>; 1]>,
    /// For each child of the best derivation, whether an alias follows it.
    /// Empty when no child's choice depends on that.
    follows: SmallVec<[bool; 4]>,
    /// Some derivation shows a display alias.
    aliased: bool,
}

/// Every tree below one forest node.
struct NodeTrees<'a> {
    /// Number of trees, saturating.
    count: usize,
    last: Choice<'a>,
    /// The choice to use when a display alias follows this node, if it
    /// differs. The structural key lists aliases after all syntax and ends
    /// where they end, so an unaliased tree sorts before an aliased one only
    /// when no later alias takes the missing entry's place.
    followed: Option<Box<Choice<'a>>>,
}

impl<'a> NodeTrees<'a> {
    fn choice(&self, aliases_follow: bool) -> &Choice<'a> {
        match &self.followed {
            Some(followed) if aliases_follow => followed,
            _ => &self.last,
        }
    }
}

/// Every tree below one root, with the best tree at index zero.
pub(super) struct RootTrees<'a> {
    forest: &'a Forest,
    language: &'static TSLanguage,
    parse_table: Tables<'a>,
    grammar: &'a Grammar,
    extras: &'a SkippedExtras,
    root: u32,
    recorded: bool,
    table_symbols: bool,
    /// The fields of each rule met so far.
    fields: Vec<Option<Vec<(u16, usize)>>>,
    nodes: HashMap<u32, NodeTrees<'a>>,
    /// Whether [`Self::tree`] can still ask for other trees than the best.
    ambiguities: Ambiguities,
    /// Tree-sitter's own choice between tied readings, once a tie needs it.
    /// `None` inside for a grammar that keeps Adze's order.
    tree_sitter: Option<Option<TreeSitterOrder<'a>>>,
    /// The best derivation of each node that has several. It stays when the
    /// node's trees are forgotten.
    chosen: HashMap<u32, Derivation<'a>>,
    /// Pairs of nodes that Tree-sitter's order does not tell apart.
    alike: HashSet<(u32, u32)>,
}

impl<'a> RootTrees<'a> {
    pub(super) fn new(
        forest: &'a Forest,
        root: u32,
        language: &'static TSLanguage,
        parse_table: Tables<'a>,
        grammar: &'a Grammar,
        extras: &'a SkippedExtras,
        ambiguities: Ambiguities,
    ) -> Result<Self, GlrError> {
        let view = forest.view();
        let symbol = SymbolId(view.kind(root) as u16);
        let recorded = forest.symbol_column(symbol).is_some();
        let mut trees = Self {
            forest,
            language,
            parse_table,
            grammar,
            extras,
            root,
            recorded,
            table_symbols: false,
            fields: Vec::new(),
            nodes: HashMap::new(),
            ambiguities,
            tree_sitter: None,
            chosen: HashMap::new(),
            alike: HashSet::new(),
        };
        trees.table_symbols = !recorded
            && root_uses_table_symbols(
                language,
                &parse_table,
                symbol,
                view.best_children(root)
                    .iter()
                    .filter(|&&id| !skipped(forest, id))
                    .count(),
            );
        trees.build()?;
        Ok(trees)
    }

    /// The best tree below the root.
    pub(super) fn best(&self) -> Result<&Built, GlrError> {
        Ok(&self.below(self.root)?.last.best)
    }

    /// The closest contest that the best tree won.
    pub(super) fn reason(&self) -> Result<Option<SelectionReason>, GlrError> {
        Ok(self.below(self.root)?.last.reason)
    }

    /// Number of trees below the root, saturating.
    pub(super) fn count(&self) -> Result<usize, GlrError> {
        Ok(self.below(self.root)?.count)
    }

    fn below(&self, id: u32) -> Result<&NodeTrees<'a>, GlrError> {
        self.nodes
            .get(&id)
            .ok_or_else(|| GlrError::Parse(format!("missing forest node {id}")))
    }

    fn derivations(&self, id: u32) -> SmallVec<[Derivation<'a>; 1]> {
        let forest = self.forest;
        let first = (forest.view().best_children(id), forest.reduction_rule(id));
        let later = forest.later_derivations(id).into_iter();
        std::iter::once(first)
            .chain(later.map(|(children, rule)| (children, Some(rule))))
            .collect()
    }

    fn count_of(&self, children: &[u32]) -> Result<usize, GlrError> {
        children.iter().try_fold(1usize, |total, &child| {
            Ok(total.saturating_mul(self.below(child)?.count))
        })
    }

    /// How many derivations use each node below the root.
    fn uses(&self) -> Result<HashMap<u32, usize>, GlrError> {
        let mut uses = HashMap::new();
        let mut pending = vec![self.root];
        while let Some(id) = pending.pop() {
            check_stop()?;
            for (children, _) in self.derivations(id) {
                for &child in children {
                    let count = uses.entry(child).or_insert(0);
                    *count += 1;
                    if *count == 1 {
                        pending.push(child);
                    }
                }
            }
        }
        Ok(uses)
    }

    /// The tree of a forest in which every node has one derivation. There is
    /// nothing to select, so keep only the trees that wait for their parent.
    fn only_tree(&mut self) -> Result<Choice<'a>, GlrError> {
        let forest = self.forest;
        let of = |id| (forest.view().best_children(id), forest.reduction_rule(id));
        let mut built: Vec<Built> = Vec::new();
        // Only a node without text can have several parents, and nodes that
        // share such parts on every level would double the work each time.
        let mut empty: HashMap<u32, Built> = HashMap::new();
        let mut pending = vec![(self.root, None)];
        while let Some((id, derivation)) = pending.pop() {
            check_stop()?;
            if let Some(tree) = empty.get(&id) {
                built.push(tree.clone());
                continue;
            }
            let (children, rule) = match derivation {
                Some(derivation) => derivation,
                None => {
                    let derivation: Derivation<'a> = of(id);
                    if !derivation.0.is_empty() {
                        pending.push((id, Some(derivation)));
                        pending.extend(derivation.0.iter().rev().map(|&child| (child, None)));
                        continue;
                    }
                    derivation
                }
            };
            let first = built.len().saturating_sub(children.len());
            let tree = self.node(id, children, rule, built.drain(first..))?;
            if !children.is_empty() && tree.tree.node.byte_range.is_empty() {
                empty.insert(id, tree.clone());
            }
            built.push(tree);
        }
        let best = built
            .pop()
            .ok_or_else(|| GlrError::Parse("missing selected forest root".into()))?;
        Ok(Choice {
            aliased: best.stats.aliased,
            best,
            reason: None,
            derivations: std::iter::once(of(self.root)).collect(),
            follows: SmallVec::new(),
        })
    }

    /// Select below every node, children first.
    fn build(&mut self) -> Result<(), GlrError> {
        if self.ambiguities == Ambiguities::Skip && !self.forest.is_packed() {
            let only = NodeTrees {
                count: 1,
                last: self.only_tree()?,
                followed: None,
            };
            self.nodes.insert(self.root, only);
            return Ok(());
        }
        // An ambiguous forest has far more nodes than its best tree. Unless
        // a summary lists the others, forget a node after its last use.
        let mut uses = match self.ambiguities {
            Ambiguities::Skip if self.forest.is_packed() => Some(self.uses()?),
            _ => None,
        };
        let mut pending = vec![(self.root, false)];
        while let Some((id, expanded)) = pending.pop() {
            check_stop()?;
            if self.nodes.contains_key(&id) {
                continue;
            }
            let mut derivations = self.derivations(id);
            if !expanded {
                pending.push((id, true));
                for (children, _) in derivations {
                    pending.extend(children.iter().map(|&child| (child, false)));
                }
                continue;
            }

            let all = derivations.clone();
            let last = self.choose(id, &mut derivations, false)?;
            // Without an alias in any derivation, what follows changes no contest.
            let depends = last.aliased
                || self.any_followed(last.derivations.iter().flat_map(|(ids, _)| *ids))?;
            let followed = if depends {
                let choice = self.choose(id, &mut derivations, true)?;
                let same = choice.derivations.first() == last.derivations.first()
                    && choice.follows == last.follows;
                (!same).then(|| Box::new(choice))
            } else {
                None
            };
            let count = derivations.iter().try_fold(0usize, |total, (ids, _)| {
                Ok::<_, GlrError>(total.saturating_add(self.count_of(ids)?))
            })?;
            if let (2.., Some(best)) = (all.len(), last.derivations.first()) {
                self.chosen.insert(id, *best);
            }
            self.nodes.insert(
                id,
                NodeTrees {
                    count,
                    last,
                    followed,
                },
            );
            let Some(uses) = &mut uses else {
                continue;
            };
            for child in all.iter().flat_map(|(children, _)| *children) {
                if let Some(count) = uses.get_mut(child) {
                    *count -= 1;
                    if *count == 0 {
                        self.nodes.remove(child);
                    }
                }
            }
        }
        Ok(())
    }

    fn any_followed<'c>(&self, mut ids: impl Iterator<Item = &'c u32>) -> Result<bool, GlrError> {
        ids.try_fold(false, |any, &id| {
            Ok(any || self.below(id)?.followed.is_some())
        })
    }

    /// Select among a node's derivations, whose children are already built.
    /// Drop derivations that project the same trees as an earlier one.
    fn choose(
        &mut self,
        id: u32,
        derivations: &mut SmallVec<[Derivation<'a>; 1]>,
        aliases_follow: bool,
    ) -> Result<Choice<'a>, GlrError> {
        let mut kept: SmallVec<[(Derivation<'a>, Built); 1]> = SmallVec::new();
        // Positions in `kept` by children. Several rules can share a row.
        let mut same_children: HashMap<&[u32], SmallVec<[usize; 1]>> = HashMap::new();
        let mut best: Option<(usize, SmallVec<[bool; 4]>)> = None;
        let mut reason: Option<SelectionReason> = None;
        let mut aliased = false;
        for &(child_ids, rule) in derivations.iter() {
            check_stop()?;
            let (built, follows) = self.derive(id, child_ids, rule, aliases_follow)?;
            aliased |= built.stats.aliased;
            // Over the same children, equal keys mean equal fields, aliases
            // and score, whichever tree each child takes.
            let rivals = same_children.entry(child_ids).or_default();
            if rivals
                .iter()
                .filter_map(|&at| kept.get(at))
                .any(|(_, known)| built.contest_in(known, aliases_follow).1.is_none())
            {
                continue;
            }
            let index = kept.len();
            rivals.push(index);
            match best.as_ref().and_then(|(at, _)| kept.get(*at)) {
                None => best = Some((index, follows)),
                Some(((known_ids, known_rule), known)) => {
                    let (mut order, mut against) = built.contest_in(known, aliases_follow);
                    if against == Some(SelectionReason::StableStructuralTieBreak) {
                        let new = self.tree_sitter_builds(id, child_ids, rule);
                        let old = self.tree_sitter_builds(id, known_ids, *known_rule);
                        let mut fits = old.cmp(&new);
                        // Two nodes can have one symbol and place, so the
                        // difference can be further down.
                        if fits.is_eq() && new != Fit::None {
                            fits = self.children_fit(known_ids, child_ids);
                        }
                        if fits.is_ne() {
                            order = fits;
                            against = Some(SelectionReason::TreeSitterOrder);
                        }
                    }
                    if order.is_lt() {
                        // A new winner beats every older rival by at least as
                        // wide a margin as it beats the previous winner.
                        reason = against;
                        best = Some((index, follows));
                    } else {
                        reason = closer_reason(reason, against);
                    }
                }
            }
            kept.push(((child_ids, rule), built));
        }
        let missing = || GlrError::Parse("forest node has no derivation".into());
        let (chosen, follows) = best.ok_or_else(missing)?;
        kept.swap(0, chosen);
        *derivations = kept.iter().map(|(derivation, _)| *derivation).collect();
        let ((children, _), best) = kept.into_iter().next().ok_or_else(missing)?;
        for (slot, &child) in children.iter().enumerate() {
            let follows = follows.get(slot).copied().unwrap_or(false);
            reason = closer_reason(reason, self.below(child)?.choice(follows).reason);
        }
        Ok(Choice {
            best,
            reason,
            derivations: derivations.clone(),
            follows,
            aliased,
        })
    }

    /// How well Tree-sitter's own tree fits this derivation of `id`. Only a parser
    /// generated from a Tree-sitter grammar asks. Any other keeps the
    /// structural order, which depends on nothing but the two trees.
    fn tree_sitter_builds(&mut self, id: u32, children: &[u32], rule: Option<RuleId>) -> Fit {
        let (forest, table, root) = (self.forest, self.parse_table, self.root);
        let (language, extras) = (self.language, self.extras);
        let order = self.tree_sitter.get_or_insert_with(|| {
            let primary_states = primary_states(language, &table)?;
            TreeSitterOrder::new(forest, root, language, table, primary_states, extras)
        });
        order.as_ref().map_or(Fit::None, |order| {
            let children = children.iter().map(|&child| node_key(forest, child));
            order.fit(node_key(forest, id), children, rule)
        })
    }

    /// Compare what Tree-sitter builds with the best trees of two rows of
    /// children that have the same symbols and places.
    fn children_fit(&mut self, left: &[u32], right: &[u32]) -> Ordering {
        let pairs = |left: &[u32], right: &[u32], pending: &mut Vec<(u32, u32)>| {
            let pairs = left.iter().copied().zip(right.iter().copied()).rev();
            pending.extend(pairs.filter(|(left, right)| left != right));
        };
        let (mut pending, mut visited) = (Vec::new(), Vec::new());
        pairs(left, right, &mut pending);
        while let Some((left, right)) = pending.pop() {
            if !self.alike.insert((left, right)) {
                continue;
            }
            visited.push((left, right));
            let (left_children, left_rule) = self.chosen(left);
            let (right_children, right_rule) = self.chosen(right);
            let known = self.tree_sitter_builds(left, left_children, left_rule);
            let other = self.tree_sitter_builds(right, right_children, right_rule);
            if known != other {
                // The nodes above these two differ as well.
                for pair in &visited {
                    self.alike.remove(pair);
                }
                return known.cmp(&other);
            }
            if known != Fit::None {
                pairs(left_children, right_children, &mut pending);
            }
        }
        Ordering::Equal
    }

    /// The best derivation of a node that is built.
    fn chosen(&self, id: u32) -> Derivation<'a> {
        let only = || {
            (
                self.forest.view().best_children(id),
                self.forest.reduction_rule(id),
            )
        };
        self.chosen.get(&id).copied().unwrap_or_else(only)
    }

    /// Build the best tree of one derivation.
    fn derive(
        &mut self,
        id: u32,
        child_ids: &[u32],
        rule: Option<RuleId>,
        aliases_follow: bool,
    ) -> Result<(Built, SmallVec<[bool; 4]>), GlrError> {
        let children = child_ids
            .iter()
            .map(|&child| Ok(self.below(child)?.last.best.clone()))
            .collect::<Result<Vec<_>, GlrError>>()?;
        let built = self.node(id, child_ids, rule, children.into_iter())?;
        if !self.any_followed(child_ids.iter())? {
            return Ok((built, SmallVec::new()));
        }
        // Choose from the right: a child needs to know whether an alias
        // follows it. The rule, not the child's choice, sets the edge alias.
        let mut later = aliases_follow;
        let mut follows: SmallVec<[bool; 4]> = SmallVec::new();
        let mut children = Vec::with_capacity(child_ids.len());
        let mut edges = built.tree.children.iter().rev();
        for &child in child_ids.iter().rev() {
            // Restored extras sit between the edges and are no children of
            // the forest node.
            let shown = &self.below(child)?.last.best.tree;
            let edge = edges
                .find(|edge| Arc::ptr_eq(&edge.subtree, shown))
                .ok_or_else(|| GlrError::Parse("missing child of a forest node".into()))?;
            let best = &self.below(child)?.choice(later).best;
            follows.push(later);
            children.push(best.clone());
            later |= best.stats.aliased || edge.display_alias().is_some();
        }
        follows.reverse();
        children.reverse();
        Ok((
            self.node(id, child_ids, rule, children.into_iter())?,
            follows,
        ))
    }

    /// Build the tree at `index`, below the root's count. Index zero is the
    /// selected tree. Subtrees that keep their best choice are shared.
    pub(super) fn tree(&mut self, index: usize) -> Result<Built, GlrError> {
        struct Pending<'f> {
            id: u32,
            index: usize,
            follows: bool,
            expanded: Option<(&'f [u32], Option<RuleId>)>,
        }
        let mut pending = vec![Pending {
            id: self.root,
            index,
            follows: false,
            expanded: None,
        }];
        let mut built: Vec<Built> = Vec::new();
        while let Some(mut item) = pending.pop() {
            check_stop()?;
            if let Some((child_ids, rule)) = item.expanded {
                let first = built.len().saturating_sub(child_ids.len());
                let tree = self.node(item.id, child_ids, rule, built.drain(first..))?;
                built.push(tree);
                continue;
            }
            let node = self.below(item.id)?;
            let choice = node.choice(item.follows);
            if item.index == 0 {
                built.push(choice.best.clone());
                continue;
            }
            let mut chosen = None;
            for (at, &(children, rule)) in choice.derivations.iter().enumerate() {
                // Another derivation may order its children's trees freely.
                let follows = if at == 0 {
                    choice.follows.clone()
                } else {
                    SmallVec::new()
                };
                chosen = Some((children, rule, follows));
                let count = self.count_of(children)?;
                if item.index < count {
                    break;
                }
                item.index -= count;
            }
            let Some((children, rule, follows)) = chosen else {
                return Err(GlrError::Parse("forest node has no derivation".into()));
            };
            // Read the remaining index as one digit per child.
            let mut rest = item.index;
            item.expanded = Some((children, rule));
            pending.push(item);
            for (slot, &child) in children.iter().enumerate().rev() {
                let count = self.below(child)?.count;
                pending.push(Pending {
                    id: child,
                    index: rest % count,
                    follows: follows.get(slot).copied().unwrap_or(false),
                    expanded: None,
                });
                rest /= count;
            }
        }
        built
            .pop()
            .ok_or_else(|| GlrError::Parse("missing selected forest root".into()))
    }

    /// Build one node over already built children.
    fn node(
        &mut self,
        id: u32,
        child_ids: &[u32],
        reduction: Option<RuleId>,
        children: impl ExactSizeIterator<Item = Built>,
    ) -> Result<Built, GlrError> {
        let forest = self.forest;
        let view = forest.view();
        let span = view.span(id);
        let symbol = SymbolId(view.kind(id) as u16);
        let symbol = if !self.language.public_symbol_map.is_null()
            && let Some(column) = self.forest.symbol_column(symbol)
        {
            SymbolId(u16::try_from(column).map_err(|_| {
                GlrError::Parse(format!(
                    "forest symbol {} column {column} exceeds u16",
                    symbol.0
                ))
            })?)
        } else if self.table_symbols {
            self.parse_table
                .symbol_to_index
                .get(&symbol)
                .and_then(|&column| u16::try_from(column).ok())
                .map(SymbolId)
                .unwrap_or(symbol)
        } else {
            symbol
        };
        let error_meta = view.error_meta(id);
        let mut stats = ForestStats::default();
        let mut child_subtrees = Vec::with_capacity(children.len());
        for child in children {
            stats.in_error |= child.stats.in_error;
            stats.cost = stats.cost.saturating_add(child.stats.cost);
            stats.node_count += child.stats.node_count;
            stats.aliased |= child.stats.aliased;
            stats.score = stats.score.saturating_add(child.stats.score);
            child_subtrees.push(child.tree);
        }

        let rule_id = if self.recorded {
            if let Some(rule) = reduction {
                let arity = child_ids.iter().filter(|&&id| !skipped(forest, id)).count();
                let lhs = if self.language.public_symbol_map.is_null() {
                    symbol
                } else {
                    self.parse_table
                        .index_to_symbol
                        .get(usize::from(symbol.0))
                        .copied()
                        .unwrap_or(symbol)
                };
                if !self
                    .parse_table
                    .rules
                    .get(usize::from(rule.0))
                    .is_some_and(|syntax| syntax.lhs == lhs && usize::from(syntax.rhs_len) == arity)
                {
                    return Err(GlrError::Parse(format!(
                        "forest node {} reduction {} disagrees with the supplied syntax table",
                        id, rule.0
                    )));
                }
            }
            reduction.map(|id| usize::from(id.0))
        } else {
            // Only a constructed forest can lack the driver's rule witness.
            forest_rule_id(
                self.language,
                &self.parse_table,
                self.grammar,
                symbol,
                child_subtrees
                    .iter()
                    .zip(child_ids)
                    .filter(|&(_, &id)| !skipped(forest, id))
                    .map(|(child, _)| child.node.symbol_id)
                    .collect::<Vec<_>>()
                    .into_iter(),
            )?
        };
        let dynamic_prec = rule_id
            .and_then(|id| self.parse_table.dynamic_prec_by_rule.get(id))
            .copied()
            .unwrap_or(0) as i32;

        let children = if child_subtrees.is_empty() {
            Vec::new()
        } else if let Some(rule_id) = rule_id {
            if self.fields.len() <= rule_id {
                self.fields.resize(rule_id + 1, None);
            }
            let fields: &[(u16, usize)] = match self.fields.get_mut(rule_id) {
                Some(known) => known.get_or_insert_with(|| {
                    fields_for_production(self.language, &self.parse_table, rule_id)
                }),
                None => &[],
            };
            let row = self.parse_table.alias_sequences.get(rule_id);
            let mut slot = 0usize;
            child_subtrees
                .into_iter()
                .zip(child_ids)
                .map(|(subtree, &id)| {
                    if skipped(forest, id) {
                        return ChildEdge {
                            subtree,
                            field_id: FIELD_NONE,
                            alias: EdgeAlias::Resolved(None),
                            is_extra: false,
                        };
                    }
                    let child_index = slot;
                    slot += 1;
                    let alias = if subtree.node.is_error {
                        None
                    } else {
                        row.and_then(|row| row.get(child_index))
                            .copied()
                            .flatten()
                            .map(|id| {
                                crate::__private::public_table_symbol_id(
                                    self.language,
                                    &self.parse_table,
                                    id,
                                )
                            })
                    };
                    let field_id = fields
                        .iter()
                        .find(|(_, position)| *position == child_index)
                        .map(|(field_id, _)| *field_id)
                        .unwrap_or(FIELD_NONE);
                    ChildEdge {
                        subtree,
                        field_id,
                        alias: EdgeAlias::Resolved(alias),
                        is_extra: false,
                    }
                })
                .collect()
        } else {
            child_subtrees
                .into_iter()
                .map(ChildEdge::new_without_field)
                .collect()
        };

        let own = children.len();
        let children = self.extras.between_edges(self.language, children);
        stats.node_count += children.len() - own;

        stats.aliased |= children.iter().any(|edge| edge.display_alias().is_some());
        let is_error = skipped(forest, id) || error_meta.missing;
        stats.node_count += 1;
        stats.score = stats.score.saturating_add(i64::from(dynamic_prec));
        stats.in_error |= is_error;
        stats.cost = stats.cost.saturating_add(error_meta.cost as usize);
        let byte_range = if error_meta.missing {
            let pos = span.start as usize;
            pos..pos
        } else {
            span.start as usize..span.end as usize
        };
        // Legacy constructors propagate a nonnegative maximum. A driver
        // reduction contributes its signed precedence exactly once.
        let score = children.iter().fold(dynamic_prec, |total, edge| {
            total.saturating_add(edge.subtree.dynamic_prec)
        });
        let tree = Arc::new(Subtree {
            node: SubtreeNode {
                symbol_id: symbol,
                is_error,
                byte_range,
            },
            children,
            dynamic_prec: score,
            alternatives: Default::default(),
        });
        Ok(Built { tree, stats })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saturated_scores_do_not_hide_the_higher_precedence() {
        let built = |score: i64| Built {
            tree: Arc::new(Subtree {
                node: SubtreeNode {
                    symbol_id: SymbolId(1),
                    is_error: false,
                    byte_range: 0..1,
                },
                children: Vec::new(),
                dynamic_prec: i32::try_from(score).unwrap_or(i32::MAX),
                alternatives: Default::default(),
            }),
            stats: ForestStats {
                score,
                ..ForestStats::default()
            },
        };
        let limit = i64::from(i32::MAX);
        assert_eq!(
            built(limit + 2).contest(&built(limit + 1)),
            (Ordering::Less, Some(SelectionReason::DynamicPrecedence))
        );
        assert_eq!(built(limit).contest(&built(limit)), (Ordering::Equal, None));
    }

    /// `s = a e c` with two reductions of `e`, one of them aliased.
    #[test]
    fn restored_extras_change_neither_the_choice_nor_its_context() {
        let mut grammar = adze_ir::builder::GrammarBuilder::new("restored")
            .token("a", "a")
            .token("b", "b")
            .token("c", "c")
            .rule("s", vec!["a", "e", "c"])
            .rule("e", vec!["b"])
            .rule("e", vec!["b"])
            .start("s")
            .build();
        let sets = adze_glr_core::FirstFollowSets::compute_normalized(&mut grammar).unwrap();
        let mut table = adze_glr_core::build_lr1_automaton(&grammar, &sets).unwrap();
        let symbol = |name: &str| {
            let mut tokens = table.grammar.tokens.iter();
            *tokens.find(|(_, token)| token.name == name).unwrap().0
        };
        let (a, b, c) = (symbol("a"), symbol("b"), symbol("c"));
        let forest = adze_glr_core::Driver::new(&table)
            .parse_tokens([(a, 0), (b, 2), (c, 3)].map(|(id, at)| (id.0.into(), at, at + 1)))
            .unwrap();
        let root = *forest.view().roots().first().unwrap();
        let language = crate::pure_parser::work_budget_tests::eof_unwind_language();
        let mut extras = SkippedExtras::default();
        extras.record(language, 1, 1..2);

        // The alias on `c` decides between the two reductions.
        let twin = table
            .rules
            .iter()
            .position(|rule| rule.rhs_len == 1)
            .unwrap();
        for (alias_on_c, aliased_twin) in [(false, twin), (true, twin), (true, twin + 1)] {
            table.alias_sequences = table
                .rules
                .iter()
                .map(|rule| vec![None; usize::from(rule.rhs_len)])
                .collect();
            table.alias_sequences[aliased_twin][0] = Some(c);
            let parent = table.rules.iter().position(|rule| rule.rhs_len == 3);
            table.alias_sequences[parent.unwrap()][2] = alias_on_c.then_some(b);
            let best = |extras: &SkippedExtras| {
                RootTrees::new(
                    &forest,
                    root,
                    language,
                    (&table).into(),
                    &table.grammar,
                    extras,
                    Ambiguities::Summarize,
                )
                .unwrap()
                .best()
                .unwrap()
                .clone()
            };
            let (plain, restored) = (best(&SkippedExtras::default()), best(&extras));
            let alias = |built: &Built, child: usize| {
                let child = &built.tree.children[child].subtree;
                child.children[0].display_alias()
            };
            assert_eq!(plain.tree.children.len(), 3);
            assert_eq!(restored.tree.children.len(), 4);
            assert_eq!(alias(&plain, 1), alias(&restored, 2), "{alias_on_c}");
            assert_eq!(restored.stats.node_count, plain.stats.node_count + 1);
        }
    }

    /// `s = a e e c` with a comment in front of the first `e`.
    #[test]
    fn the_tree_of_an_unambiguous_forest_is_the_one_that_selection_finds() {
        let mut grammar = adze_ir::builder::GrammarBuilder::new("only")
            .token("a", "a")
            .token("b", "b")
            .token("c", "c")
            .rule("s", vec!["a", "e", "e", "c"])
            .rule("e", vec!["b"])
            .start("s")
            .build();
        let sets = adze_glr_core::FirstFollowSets::compute_normalized(&mut grammar).unwrap();
        let mut table = adze_glr_core::build_lr1_automaton(&grammar, &sets).unwrap();
        let symbol = |name: &str| {
            let mut tokens = table.grammar.tokens.iter();
            *tokens.find(|(_, token)| token.name == name).unwrap().0
        };
        let (a, b, c) = (symbol("a"), symbol("b"), symbol("c"));
        let tokens = [(a, 0), (b, 2), (b, 3), (c, 4)];
        let forest = adze_glr_core::Driver::new(&table)
            .parse_tokens(tokens.map(|(id, at)| (id.0.into(), at, at + 1)))
            .unwrap();
        assert!(!forest.is_packed());
        let root = *forest.view().roots().first().unwrap();
        let language = crate::pure_parser::work_budget_tests::eof_unwind_language();
        let mut extras = SkippedExtras::default();
        extras.record(language, 1, 1..2);
        table.alias_sequences = table
            .rules
            .iter()
            .map(|rule| vec![Some(c); usize::from(rule.rhs_len)])
            .collect();
        table.dynamic_prec_by_rule = vec![3; table.rules.len()];

        let found = |ambiguities| {
            let trees = RootTrees::new(
                &forest,
                root,
                language,
                (&table).into(),
                &table.grammar,
                &extras,
                ambiguities,
            )
            .unwrap();
            let best = trees.best().unwrap();
            assert_eq!((trees.count().unwrap(), trees.reason().unwrap()), (1, None));
            let stats = &best.stats;
            let stats = (stats.in_error, stats.cost, stats.node_count, stats.score);
            (format!("{:?}", best.tree), stats, best.stats.aliased)
        };
        let only = found(Ambiguities::Skip);
        assert_eq!(only, found(Ambiguities::Summarize));
        // Seven nodes and the comment, with a score of 3 for each rule.
        assert_eq!((only.1.2, only.1.3, only.2), (8, 9, true));
    }

    #[test]
    fn parents_share_a_part_without_text() {
        let mut grammar = adze_ir::builder::GrammarBuilder::new("shared")
            .token("x", "x")
            .token("a", "a")
            .token("y", "y")
            .rule("s", vec!["x", "e6", "y"])
            .rule("e6", vec!["e5", "e5"])
            .rule("e5", vec!["e4", "e4"])
            .rule("e4", vec!["e3", "e3"])
            .rule("e3", vec!["e2", "e2"])
            .rule("e2", vec!["e1", "e1"])
            .rule("e1", vec!["a"])
            .rule("e1", vec![])
            .start("s")
            .build();
        let sets = adze_glr_core::FirstFollowSets::compute_normalized(&mut grammar).unwrap();
        let table = adze_glr_core::build_lr1_automaton(&grammar, &sets).unwrap();
        let symbol = |name: &str| {
            let mut tokens = table.grammar.tokens.iter();
            u32::from(tokens.find(|(_, token)| token.name == name).unwrap().0.0)
        };
        let forest = adze_glr_core::Driver::new(&table)
            .parse_tokens([(symbol("x"), 0, 1), (symbol("y"), 1, 2)])
            .unwrap();
        assert!(!forest.is_packed());
        let extras = SkippedExtras::default();
        let trees = RootTrees::new(
            &forest,
            *forest.view().roots().first().unwrap(),
            crate::pure_parser::work_budget_tests::eof_unwind_language(),
            (&table).into(),
            &table.grammar,
            &extras,
            Ambiguities::Skip,
        );
        let trees = trees.unwrap();
        let (mut pending, mut count) = (vec![&trees.best().unwrap().tree], 0);
        let mut distinct = HashSet::new();
        while let Some(tree) = pending.pop() {
            count += 1;
            distinct.insert(Arc::as_ptr(tree));
            pending.extend(tree.children.iter().map(|edge| &edge.subtree));
        }
        assert_eq!(count, 66);
        assert!(distinct.len() < count, "{}", distinct.len());
    }
}
