//! Conflict resolution from the precedence of each step in a production.
//!
//! Tree-sitter attaches a level to every child of a flattened production and
//! compares the items that could shift a token with the items that could
//! reduce on it. The decision therefore depends on what the parser has read,
//! not on which operator token comes next. For example, after `-f` the token
//! `(` continues a call, and the call's level competes with that of `-`, even
//! though `(` itself belongs to an argument list without any precedence.

use super::rows::Step;
use crate::FirstFollowSets;
use crate::canonical::Core;
use crate::lr_items::RuleIndex;
use adze_ir::{Associativity, ProductionId, Rule, Symbol, SymbolId};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// Precedence of one step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    /// Extras with parts: the token that opens one, and the rule to parse
    /// from there. The rule covers the opening token again.
    pub structured_extras: Vec<(SymbolId, SymbolId)>,
    /// The `reserved` sets: tokens that are never read as the word token, not
    /// even where the grammar has no use for them.
    pub reserved: Vec<BTreeSet<SymbolId>>,
    /// The set for a child, by production and position. The first one holds
    /// for any other child.
    pub reserved_steps: BTreeMap<(ProductionId, usize), usize>,
    /// Children whose alias Tree-sitter takes as the symbol's own name, because
    /// the symbol never appears without one. Its states do not keep such an
    /// alias apart.
    pub default_aliases: BTreeSet<(ProductionId, usize)>,
    /// Helper rules that `repeat` and `repeat1` stand for.
    pub repetitions: BTreeSet<SymbolId>,
    /// Empty rules that stand for a token at the end of the input, where
    /// Tree-sitter's lexer reads a NUL character.
    pub ends: BTreeSet<SymbolId>,
    /// Each keyword, paired with the word token. States where such a pair
    /// interferes still merge if the automaton is too large otherwise.
    pub keywords: BTreeSet<(SymbolId, SymbolId)>,
    /// Pairs of a keyword and another token. Where a state offers both without
    /// the word, Tree-sitter does not count the first one as a keyword.
    pub rivals: BTreeSet<(SymbolId, SymbolId)>,
    /// Pairs that only interfere in invalid text. Tree-sitter joins states in
    /// spite of them.
    pub harmless: BTreeSet<(SymbolId, SymbolId)>,
    /// The tokens in the order of Tree-sitter's numbers: those that only the
    /// scanner gives, then the others by their first place in the grammar.
    /// Which states merge depends on it.
    pub tokens: Vec<SymbolId>,
}

impl StepPrecedences {
    /// Whether `rule` adds an element to a repetition that has some already.
    pub(super) fn continues(&self, rule: &Rule) -> bool {
        rule.rhs.first() == Some(&Symbol::NonTerminal(rule.lhs))
            && self.repetitions.contains(&rule.lhs)
    }

    /// The `reserved` sets of the children from `position` on, each with its
    /// place behind that. Children with the first set are left out.
    pub(super) fn sets_from(&self, id: ProductionId, position: usize) -> Vec<(usize, usize)> {
        let sets = self.reserved_steps.range((id, position)..=(id, usize::MAX));
        sets.map(|((_, at), set)| (at - position, *set)).collect()
    }

    /// Whether two productions rank alike once the dot is at `position`. The
    /// step before the dot still counts.
    pub(super) fn agree_from(
        &self,
        left: ProductionId,
        right: ProductionId,
        position: usize,
    ) -> bool {
        let rank = |id| {
            let production = self.productions.get(&id);
            let steps = production.and_then(|known| known.steps.get(position.saturating_sub(1)..));
            (
                production.map_or(0, |known| known.dynamic),
                steps.unwrap_or_default(),
                self.sets_from(id, position),
            )
        };
        rank(left) == rank(right)
    }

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
    fn level(&self, rule: &Rule, position: usize) -> (Level, Option<Associativity>) {
        position
            .checked_sub(1)
            .zip(self.steps.productions.get(&rule.production_id))
            .and_then(|(before, production)| production.steps.get(before))
            .copied()
            .unwrap_or_default()
    }

    fn can_shift(&self, rule: &Rule, position: usize, lookahead: SymbolId) -> bool {
        match rule.rhs.get(position) {
            Some(Symbol::Terminal(id) | Symbol::External(id)) => *id == lookahead,
            Some(Symbol::NonTerminal(id)) => self
                .first_follow
                .first(*id)
                .is_some_and(|first| first.contains(usize::from(lookahead.0))),
            _ => false,
        }
    }

    /// Whether a completed element starts a second repetition, though the first
    /// one can take it and the next element too.
    ///
    /// In `repeat(blank) optional("=") repeat(blank)`, every split of the
    /// blanks is valid. Tree-sitter keeps such a choice in its table with the
    /// shift marked as a repetition, and its parser never follows that shift.
    /// So the first repetition goes on while the next token can begin another
    /// element, and `=` cannot become part of what follows the second one.
    fn starts_again(&self, element: &Rule, reductions: &[&Rule], lookahead: SymbolId) -> bool {
        let list = element.lhs;
        let longer = |rule: &&Rule| match rule.rhs.split_first() {
            Some((Symbol::NonTerminal(first), rest)) => {
                rule.lhs == list && *first == list && rest == element.rhs
            }
            _ => false,
        };
        self.steps.repetitions.contains(&list)
            && self.can_shift(element, 0, lookahead)
            && reductions.iter().any(longer)
            && !self.goes_on_after(list, lookahead)
    }

    /// Whether any rule can read `lookahead` right after the repetition `list`,
    /// other than as its next element. The author's precedence decides there.
    fn goes_on_after(&self, list: SymbolId, lookahead: SymbolId) -> bool {
        let mut rules = self.rules.rules().filter(|rule| rule.lhs != list);
        rules.any(|rule| {
            let places = rule.rhs.iter().enumerate();
            let mut places = places.filter(|(_, child)| **child == Symbol::NonTerminal(list));
            places.any(|(place, _)| {
                let is_list = |child| rule.rhs.get(child) == Some(&Symbol::NonTerminal(list));
                if place + 1 < rule.rhs.len() {
                    // The first of two repetitions is the choice in question.
                    // After a second one, a third could need the element.
                    let first = !place.checked_sub(1).is_some_and(is_list);
                    !(first && is_list(place + 1)) && self.can_shift(rule, place + 1, lookahead)
                } else {
                    let follow = self.first_follow.follow(rule.lhs);
                    follow.is_some_and(|follow| follow.contains(usize::from(lookahead.0)))
                }
            })
        })
    }

    /// Resolve one cell of the state with these items. Alternatives that the
    /// grammar does not rank stay in the cell for the GLR driver.
    pub(super) fn resolve(
        &self,
        items: &[(Core, usize)],
        lookahead: SymbolId,
        cell: &mut Vec<Step>,
    ) {
        // Tree-sitter tries the end of the input before a NUL character.
        let at_end = |step: &Step| match step {
            Step::Reduce(id) => {
                (self.rules.get(*id)).is_some_and(|rule| self.steps.ends.contains(&rule.lhs))
            }
            _ => false,
        };
        if !cell.iter().all(at_end) {
            cell.retain(|step| !at_end(step));
        }
        let completed: Vec<_> = (cell.iter())
            .filter_map(|step| match step {
                Step::Reduce(id) => self.rules.get(*id),
                _ => None,
            })
            .collect();
        cell.retain(|step| match step {
            Step::Reduce(id) => (self.rules.get(*id))
                .is_none_or(|rule| !self.starts_again(rule, &completed, lookahead)),
            _ => true,
        });
        let mut reductions = BTreeMap::new();
        for action in cell.iter() {
            if let Step::Reduce(id) = action
                && let Some(rule) = self.rules.get(*id)
            {
                let (level, side) = match rule.rhs.as_slice() {
                    [Symbol::Epsilon] => (Level::Unranked, None),
                    children => self.level(rule, children.len()),
                };
                reductions.insert(*id, (rule.lhs, level, side));
            }
        }
        // An item at the start says nothing about what the parser has read.
        let mut shifts = BTreeSet::new();
        for &((id, position), _) in items {
            if position > 0
                && let Some(rule) = self.rules.get(id)
                && self.can_shift(rule, position, lookahead)
            {
                shifts.insert((self.level(rule, position).0, rule.lhs));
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
            Step::Reduce(id) => kept.contains(id),
            _ => true,
        });
        if !cell.iter().any(Step::shifts) {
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
            cell.retain(|action| action.shifts() == keep_shift);
        }
    }
}
