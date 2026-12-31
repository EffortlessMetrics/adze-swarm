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
use adze_ir::{Associativity, ProductionId, Rule, RuleId, Symbol, SymbolId};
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

/// Whether `rule` adds `element`, one repeated part, to the repetition that
/// `element` can also begin.
fn goes_on(rule: &Rule, element: &Rule) -> bool {
    match rule.rhs.split_first() {
        Some((Symbol::NonTerminal(first), rest)) => {
            rule.lhs == element.lhs && *first == element.lhs && rest == element.rhs
        }
        _ => false,
    }
}

pub(super) struct StepResolver<'a> {
    pub(super) rules: &'a RuleIndex<'a>,
    pub(super) first_follow: &'a FirstFollowSets,
    pub(super) steps: &'a StepPrecedences,
    /// See [`second_places`].
    pub(super) second: BTreeMap<SymbolId, Vec<(RuleId, usize)>>,
}

/// For each repetition, where it can stand directly behind itself: the rules
/// and positions that begin with it there. In `repeat1(def) optional(expr)`,
/// `expr` can begin with definitions of its own.
pub(super) fn second_places(
    rules: &RuleIndex<'_>,
    steps: &StepPrecedences,
) -> BTreeMap<SymbolId, Vec<(RuleId, usize)>> {
    let mut first: BTreeMap<SymbolId, Vec<(RuleId, SymbolId)>> = BTreeMap::new();
    for (id, rule) in (0..).map(RuleId).zip(rules.rules()) {
        if let Some(Symbol::NonTerminal(child)) = rule.rhs.first() {
            first.entry(rule.lhs).or_default().push((id, *child));
        }
    }
    let mut second: BTreeMap<SymbolId, BTreeSet<(RuleId, usize)>> = BTreeMap::new();
    for (id, rule) in (0..).map(RuleId).zip(rules.rules()) {
        for (place, pair) in rule.rhs.windows(2).enumerate() {
            let [Symbol::NonTerminal(list), Symbol::NonTerminal(next)] = pair else {
                continue;
            };
            if !steps.repetitions.contains(list) || rule.lhs == *list {
                continue;
            }
            let found = second.entry(*list).or_default();
            if next == list {
                found.insert((id, place + 1));
                continue;
            }
            let mut seen = BTreeSet::from([*next]);
            let mut pending = vec![*next];
            while let Some(symbol) = pending.pop() {
                for (id, child) in first.get(&symbol).into_iter().flatten() {
                    if child == list {
                        found.insert((*id, 0));
                    } else if seen.insert(*child) {
                        pending.push(*child);
                    }
                }
            }
        }
    }
    let places = second.into_iter();
    places
        .map(|(list, places)| (list, places.into_iter().collect()))
        .collect()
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
        self.steps.repetitions.contains(&list)
            && reductions.iter().any(|rule| goes_on(rule, element))
            && (self.second_rank(list, lookahead) == Some(Ordering::Less)
                || self.can_shift(element, 0, lookahead) && !self.goes_on_after(list, lookahead))
    }

    /// Whether another way to split two repetitions outranks this one.
    fn yields(&self, rule: &Rule, reductions: &[&Rule], lookahead: SymbolId) -> bool {
        self.starts_again(rule, reductions, lookahead)
            || self.steps.repetitions.contains(&rule.lhs)
                && reductions.iter().any(|element| goes_on(rule, element))
                && self.second_rank(rule.lhs, lookahead) == Some(Ordering::Greater)
    }

    /// How what follows a second repetition ranks against going on with the
    /// first one, if the next token can only follow a second one in one way.
    ///
    /// For `def f; def g; f`, Tree-sitter compares the end of the repetition
    /// `def f; def g;` with an expression that begins at the second `def`. The
    /// level of that expression decides.
    fn second_rank(&self, list: SymbolId, lookahead: SymbolId) -> Option<Ordering> {
        let mut found = None;
        for (id, place) in self.second.get(&list)? {
            let rule = self.rules.get(*id)?;
            if place + 1 == rule.rhs.len() {
                let follow = self.first_follow.follow(rule.lhs);
                if follow.is_some_and(|follow| follow.contains(usize::from(lookahead.0))) {
                    return None;
                }
            } else if self.can_shift(rule, place + 1, lookahead) {
                let level = (self.level(rule, place + 1).0, rule.lhs);
                let order = (self.steps).compare(level, Level::Unranked, &BTreeSet::from([list]));
                if found.is_some_and(|found| found != order) {
                    return None;
                }
                found = Some(order);
            }
        }
        found
    }

    /// Whether something can read `lookahead` right behind a second repetition,
    /// other than as its next element. The author's precedence decides there.
    fn goes_on_after(&self, list: SymbolId, lookahead: SymbolId) -> bool {
        let mut places = self.second.get(&list).into_iter().flatten();
        places.any(|(id, place)| {
            self.rules.get(*id).is_some_and(|rule| {
                if place + 1 < rule.rhs.len() {
                    self.can_shift(rule, place + 1, lookahead)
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
            Step::Reduce(id) => {
                (self.rules.get(*id)).is_none_or(|rule| !self.yields(rule, &completed, lookahead))
            }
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
