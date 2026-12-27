//! Conflict resolution from the precedence of each step in a production.
//!
//! Tree-sitter attaches a level to every child of a flattened production and
//! compares the items that could shift a token with the items that could
//! reduce on it. The decision therefore depends on what the parser has read,
//! not on which operator token comes next. For example, after `-f` the token
//! `(` continues a call, and the call's level competes with that of `-`, even
//! though `(` itself belongs to an argument list without any precedence.

use crate::lr_items::RuleIndex;
use crate::{Action, FirstFollowSets, ItemSet, LRItem};
use adze_ir::{Associativity, ProductionId, Rule, Symbol, SymbolId};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// Precedence of one step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// The step has no declared level, which ranks as zero.
    #[default]
    Unranked,
    /// A number. Higher binds tighter.
    Number(i16),
    /// A name from the grammar's `precedences`, as an index the caller picks.
    Named(u16),
}

/// One entry of a `precedences` list, from tightest to loosest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RankedEntry {
    /// Every step with this named level.
    Named(u16),
    /// Every production of this rule.
    Rule(SymbolId),
}

/// Precedence of one production, as the grammar's author wrote it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProductionPrecedence {
    /// Level and associativity after each child, in production order.
    pub steps: Vec<(Level, Option<Associativity>)>,
    /// Score that ranks the surviving parses at run time.
    pub dynamic: i16,
}

/// Declared precedence of an imported grammar.
///
/// A production absent from the map is unranked and has no associativity.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepPrecedences {
    /// Precedence by production.
    pub productions: BTreeMap<ProductionId, ProductionPrecedence>,
    /// The `precedences` lists. Two entries compare by the first list that
    /// holds both of them, and are equal when none does.
    pub orderings: Vec<Vec<RankedEntry>>,
}

impl StepPrecedences {
    fn compare(
        &self,
        (left, left_rule): (Level, SymbolId),
        right: Level,
        right_rules: &BTreeSet<SymbolId>,
    ) -> Ordering {
        let number = |level| match level {
            Level::Unranked => Some(0),
            Level::Number(value) => Some(value),
            Level::Named(_) => None,
        };
        if let (Some(a), Some(b)) = (number(left), number(right))
            && (a != 0 || b != 0)
        {
            return a.cmp(&b);
        }
        for list in &self.orderings {
            let mut seen = None;
            for entry in list {
                let is_left = match entry {
                    RankedEntry::Named(name) => left == Level::Named(*name),
                    RankedEntry::Rule(rule) => *rule == left_rule,
                };
                let is_right = match entry {
                    RankedEntry::Named(name) => right == Level::Named(*name),
                    RankedEntry::Rule(rule) => right_rules.contains(rule),
                };
                match seen {
                    Some(Ordering::Greater) if is_right && !is_left => return Ordering::Greater,
                    Some(Ordering::Less) if is_left => return Ordering::Less,
                    None if is_left => seen = Some(Ordering::Greater),
                    None if is_right => seen = Some(Ordering::Less),
                    _ => {}
                }
            }
        }
        Ordering::Equal
    }
}

pub(super) struct StepResolver<'a> {
    pub(super) rules: &'a RuleIndex<'a>,
    pub(super) first_follow: &'a FirstFollowSets,
    pub(super) steps: &'a StepPrecedences,
}

impl StepResolver<'_> {
    /// The step before the dot decides. An item at the start has none.
    fn level(&self, item: &LRItem, rule: &Rule) -> (Level, Option<Associativity>) {
        item.position
            .checked_sub(1)
            .zip(self.steps.productions.get(&rule.production_id))
            .and_then(|(before, production)| production.steps.get(before))
            .copied()
            .unwrap_or_default()
    }

    fn can_shift(&self, item: &LRItem, lookahead: SymbolId) -> bool {
        let next = self
            .rules
            .get(item.rule_id)
            .and_then(|rule| rule.rhs.get(item.position));
        match next {
            Some(Symbol::Terminal(id) | Symbol::External(id)) => *id == lookahead,
            Some(Symbol::NonTerminal(id)) => self
                .first_follow
                .first(*id)
                .is_some_and(|first| first.contains(usize::from(lookahead.0))),
            _ => false,
        }
    }

    /// Resolve one cell. Alternatives that the grammar does not rank stay in
    /// the cell for the GLR driver.
    pub(super) fn resolve(&self, state: &ItemSet, lookahead: SymbolId, cell: &mut Vec<Action>) {
        let mut reductions = BTreeMap::new();
        let mut shifts = BTreeSet::new();
        for item in &state.items {
            let Some(rule) = self.rules.get(item.rule_id) else {
                continue;
            };
            if item.reduces(rule) {
                if item.lookahead == lookahead {
                    let (level, side) = match rule.rhs.as_slice() {
                        [Symbol::Epsilon] => (Level::Unranked, None),
                        _ => self.level(item, rule),
                    };
                    reductions.insert(item.rule_id, (rule.lhs, level, side));
                }
            } else if item.position > 0 && self.can_shift(item, lookahead) {
                shifts.insert((self.level(item, rule).0, rule.lhs));
            }
        }

        // Keep the reductions that no other one outranks.
        let mut kept = BTreeSet::new();
        let mut sides = Vec::new();
        let mut rules = BTreeSet::new();
        let mut winner = Level::Unranked;
        for (&id, &(lhs, level, side)) in &reductions {
            let order = if kept.is_empty() {
                Ordering::Equal
            } else {
                self.steps.compare((level, lhs), winner, &rules)
            };
            match order {
                Ordering::Less => continue,
                Ordering::Greater => {
                    kept.clear();
                    sides.clear();
                    rules.clear();
                }
                Ordering::Equal => {}
            }
            winner = level;
            kept.insert(id);
            sides.push(side);
            rules.insert(lhs);
        }
        if kept.is_empty() {
            return;
        }
        cell.retain(|action| match action {
            Action::Reduce(id) => kept.contains(id),
            _ => true,
        });
        if !cell.iter().any(|action| matches!(action, Action::Shift(_))) {
            return;
        }

        let orders: BTreeSet<_> = shifts
            .iter()
            .map(|&shift| self.steps.compare(shift, winner, &rules))
            .collect();
        let more = orders.contains(&Ordering::Greater);
        let less = orders.contains(&Ordering::Less);
        let keep_shift = match (more, less) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            // Different shifts compare in opposite ways.
            (true, true) => None,
            (false, false) => match sides.split_first() {
                Some((Some(side), rest)) if rest.iter().all(|other| *other == Some(*side)) => {
                    match side {
                        Associativity::Left => Some(false),
                        Associativity::Right => Some(true),
                        Associativity::None => None,
                    }
                }
                _ => None,
            },
        };
        if let Some(keep_shift) = keep_shift {
            cell.retain(|action| matches!(action, Action::Shift(_)) == keep_shift);
        }
    }
}
