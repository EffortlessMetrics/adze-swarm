//! Turn a packed driver forest into selected and alternative subtrees.
//!
//! The driver shares equal stacks, so one forest node can have several
//! derivations and a forest can hold exponentially many trees. Error cost,
//! dynamic precedence and the structural key all compose from children, so
//! the best tree of a node uses the best tree of each child. Selection visits
//! each derivation once instead of listing every tree.

use super::*;
use adze_ir::RuleId;
use ahash::AHashMap;
use smallvec::SmallVec;
use std::cmp::Ordering;

/// Totals over one complete subtree.
#[derive(Clone, Copy, Default)]
pub(super) struct ForestStats {
    pub(super) in_error: bool,
    pub(super) cost: usize,
    pub(super) node_count: usize,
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
        let order = other.tree.dynamic_prec.cmp(&self.tree.dynamic_prec);
        if order.is_ne() {
            return (order, Some(SelectionReason::DynamicPrecedence));
        }
        let order = compare_subtrees(&self.tree, &other.tree);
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
        Some(SelectionReason::StableStructuralTieBreak) => 3,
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

fn skipped(forest: &Forest, id: u32) -> bool {
    let view = forest.view();
    view.kind(id) == u32::from(ERROR_SYMBOL.0) || view.error_meta(id).is_error
}

/// Children and rule of one derivation.
type Derivation<'a> = (&'a [u32], Option<RuleId>);

/// Every tree below one forest node.
pub(super) struct NodeTrees<'a> {
    pub(super) best: Built,
    /// Number of trees, saturating.
    pub(super) count: usize,
    /// The closest contest among the choices inside the best tree. Any tree
    /// that ties with it first differs at one of those choices, where the
    /// two derivations also tie.
    pub(super) reason: Option<SelectionReason>,
    /// The best derivation comes first.
    derivations: SmallVec<[Derivation<'a>; 1]>,
}

/// Every tree below one root, with the best tree at index zero.
pub(super) struct RootTrees<'a> {
    forest: &'a Forest,
    language: &'static TSLanguage,
    parse_table: &'a ParseTable,
    grammar: &'a Grammar,
    extras: &'a SkippedExtras,
    root: u32,
    recorded: bool,
    table_symbols: bool,
    fields: AHashMap<usize, Vec<(u16, usize)>>,
    nodes: AHashMap<u32, NodeTrees<'a>>,
}

impl<'a> RootTrees<'a> {
    pub(super) fn new(
        forest: &'a Forest,
        root: u32,
        language: &'static TSLanguage,
        parse_table: &'a ParseTable,
        grammar: &'a Grammar,
        extras: &'a SkippedExtras,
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
            fields: AHashMap::new(),
            nodes: AHashMap::new(),
        };
        trees.table_symbols = !recorded
            && root_uses_table_symbols(
                language,
                parse_table,
                symbol,
                view.best_children(root)
                    .iter()
                    .filter(|&&id| !skipped(forest, id))
                    .count(),
            );
        trees.build()?;
        Ok(trees)
    }

    /// Selection over every tree below the root.
    pub(super) fn top(&self) -> Result<&NodeTrees<'a>, GlrError> {
        self.below(self.root)
    }

    fn below(&self, id: u32) -> Result<&NodeTrees<'a>, GlrError> {
        self.nodes
            .get(&id)
            .ok_or_else(|| GlrError::Parse(format!("missing forest node {id}")))
    }

    fn derivations(&self, id: u32) -> SmallVec<[Derivation<'a>; 1]> {
        let forest = self.forest;
        let first = (forest.view().best_children(id), forest.reduction_rule(id));
        let later = forest.later_derivations(id).iter();
        std::iter::once(first)
            .chain(later.map(|(children, rule)| (children.as_slice(), Some(*rule))))
            .collect()
    }

    fn count_of(&self, children: &[u32]) -> Result<usize, GlrError> {
        children.iter().try_fold(1usize, |total, &child| {
            Ok(total.saturating_mul(self.below(child)?.count))
        })
    }

    /// Select below every node, children first.
    fn build(&mut self) -> Result<(), GlrError> {
        let mut pending = vec![(self.root, false)];
        while let Some((id, expanded)) = pending.pop() {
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

            let mut best: Option<(usize, Built)> = None;
            let mut reason: Option<SelectionReason> = None;
            let mut count = 0usize;
            for (index, &(child_ids, rule)) in derivations.iter().enumerate() {
                count = count.saturating_add(self.count_of(child_ids)?);
                let children = child_ids
                    .iter()
                    .map(|&child| Ok(self.below(child)?.best.clone()))
                    .collect::<Result<_, GlrError>>()?;
                let built = self.node(id, child_ids, rule, children)?;
                let Some((_, known)) = &best else {
                    best = Some((index, built));
                    continue;
                };
                let (order, against) = built.contest(known);
                if order.is_lt() {
                    // A new winner beats every older rival by at least as
                    // wide a margin as it beats the previous winner.
                    reason = against;
                    best = Some((index, built));
                } else {
                    reason = closer_reason(reason, against);
                }
            }
            let (chosen, best) =
                best.ok_or_else(|| GlrError::Parse("forest node has no derivation".into()))?;
            derivations.swap(0, chosen);
            if let Some((children, _)) = derivations.first() {
                for &child in *children {
                    reason = closer_reason(reason, self.below(child)?.reason);
                }
            }
            self.nodes.insert(
                id,
                NodeTrees {
                    best,
                    count,
                    reason,
                    derivations,
                },
            );
        }
        Ok(())
    }

    /// Build the tree at `index`, below the root's count. Index zero is the
    /// selected tree. Subtrees that keep their best choice are shared.
    pub(super) fn tree(&mut self, index: usize) -> Result<Built, GlrError> {
        struct Pending<'f> {
            id: u32,
            index: usize,
            expanded: Option<(&'f [u32], Option<RuleId>)>,
        }
        let mut pending = vec![Pending {
            id: self.root,
            index,
            expanded: None,
        }];
        let mut built: Vec<Built> = Vec::new();
        while let Some(mut item) = pending.pop() {
            if let Some((child_ids, rule)) = item.expanded {
                let children = built.split_off(built.len() - child_ids.len());
                built.push(self.node(item.id, child_ids, rule, children)?);
                continue;
            }
            let node = self.below(item.id)?;
            if item.index == 0 {
                built.push(node.best.clone());
                continue;
            }
            let mut chosen = None;
            for &(children, rule) in &node.derivations {
                chosen = Some((children, rule));
                let count = self.count_of(children)?;
                if item.index < count {
                    break;
                }
                item.index -= count;
            }
            let Some(chosen) = chosen else {
                return Err(GlrError::Parse("forest node has no derivation".into()));
            };
            // Read the remaining index as one digit per child.
            let mut rest = item.index;
            item.expanded = Some(chosen);
            pending.push(item);
            for &child in chosen.0.iter().rev() {
                let count = self.below(child)?.count;
                pending.push(Pending {
                    id: child,
                    index: rest % count,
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
        children: Vec<Built>,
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
                self.parse_table,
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
            let fields = self
                .fields
                .entry(rule_id)
                .or_insert_with(|| fields_for_production(self.language, self.parse_table, rule_id));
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
                                    self.parse_table,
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
                    }
                })
                .collect()
        } else {
            child_subtrees
                .into_iter()
                .map(ChildEdge::new_without_field)
                .collect()
        };

        let children = self.extras.between(children);

        let is_error = skipped(forest, id) || error_meta.missing;
        stats.node_count += 1;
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
