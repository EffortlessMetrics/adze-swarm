//! What it means for the rule with an optional or repeated part to reduce it.
//!
//! `Expr -> Expr "not"? "in" Expr` becomes `Expr -> Expr Part "in" Expr`, where
//! `Part` is a rule of its own without a level. At `a | b . in c` that part is
//! empty, so the parser has to reduce it. For the author nothing ends there:
//! `in` continues the outer rule, whose level competes with the one of `|`.
//! At `a .. b . + c` with `Range -> Expr ".." Expr?`, reducing the part ends
//! the range, so the level of the range decides.

use super::precedence::{PrecTables, ShiftItems, enclosing};
use crate::FirstFollowSets;
use crate::lr_items::RuleIndex;
use adze_ir::{Grammar, RuleId, Symbol, SymbolId};
use std::collections::{BTreeMap, BTreeSet};

/// The step of a written rule that a reduction stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Meaning {
    /// One of these rules goes on with the token.
    GoesOn(BTreeSet<RuleId>),
    /// This rule ends.
    Ends {
        rule: RuleId,
        /// The parts it ends with are left out, so the same rule could also go
        /// on with them.
        leaves_out: bool,
    },
}

/// The places that use each generated part.
pub(super) struct OptionalLevels<'a> {
    rules: &'a RuleIndex<'a>,
    first_follow: &'a FirstFollowSets,
    prec: &'a PrecTables,
    /// The only rule with this part, and the position after it.
    parents: BTreeMap<SymbolId, (RuleId, usize)>,
}

impl<'a> OptionalLevels<'a> {
    pub(super) fn new(
        grammar: &Grammar,
        rules: &'a RuleIndex<'a>,
        first_follow: &'a FirstFollowSets,
        prec: &'a PrecTables,
    ) -> Self {
        // Expansion gives a part no name or a hidden one, and never shares it.
        let generated = |id: SymbolId| {
            grammar
                .rule_names
                .get(&id)
                .is_none_or(|name| name.starts_with('_') || name.ends_with("_vec_contents"))
                && rules.alternatives(id).is_some_and(|alternatives| {
                    alternatives.iter().all(|rule| prec.level(*rule).is_none())
                })
        };
        let mut uses: BTreeMap<SymbolId, Vec<(RuleId, usize)>> = BTreeMap::new();
        for (id, rule) in (0..).map(RuleId).zip(rules.rules()) {
            for (position, symbol) in rule.rhs.iter().enumerate() {
                if let Symbol::NonTerminal(part) = symbol
                    && *part != rule.lhs
                {
                    uses.entry(*part).or_default().push((id, position + 1));
                }
            }
        }
        let parents = uses
            .into_iter()
            .filter_map(|(part, uses)| match uses.as_slice() {
                [only] if generated(part) => Some((part, *only)),
                _ => None,
            })
            .collect();
        Self {
            rules,
            first_follow,
            prec,
            parents,
        }
    }

    /// What reducing `id` before `token` stands for, if it completes a
    /// generated part. `items` are those of the state.
    pub(super) fn meaning(
        &self,
        id: RuleId,
        items: &[(crate::canonical::Core, usize)],
        token: SymbolId,
    ) -> Option<Meaning> {
        let reduced = self.rules.get(id)?;
        let empty = matches!(reduced.rhs.as_slice(), [] | [Symbol::Epsilon]);
        let mut part = reduced.lhs;
        // Hidden rules that a grammar author wrote can form a cycle.
        for _ in 0..=self.parents.len() {
            let &(parent, after) = self.parents.get(&part)?;
            // Another element of a list, not the end of it.
            let mut recursions = self.rules.alternatives(part)?.iter().filter_map(|rule| {
                let rhs = &self.rules.get(*rule)?.rhs;
                let position = rhs.iter().position(|s| *s == Symbol::NonTerminal(part))?;
                rhs.get(position + 1..)
            });
            if recursions.any(|rest| self.starts(rest, token).0) {
                return None;
            }
            let rule = self.rules.get(parent)?;
            let (starts, nullable) = self.starts(rule.rhs.get(after..)?, token);
            if starts {
                // The rule has read nothing yet if it begins with an empty
                // part. Then it competes for the rule around it.
                let around = if empty && after == 1 {
                    enclosing(self.rules, items, parent)
                } else {
                    BTreeSet::new()
                };
                let rules = if around.is_empty() {
                    BTreeSet::from([parent])
                } else {
                    around
                };
                // Without a level around it, the part counts as level 0 against
                // another rule that ends here, like any rule without a level.
                let ranked = rules.iter().any(|rule| self.prec.level(*rule).is_some());
                return ranked.then_some(Meaning::GoesOn(rules));
            }
            if !nullable {
                return None;
            }
            if self.prec.level(parent).is_none() && self.parents.contains_key(&rule.lhs) {
                part = rule.lhs;
                continue;
            }
            return Some(Meaning::Ends {
                rule: parent,
                leaves_out: empty,
            });
        }
        None
    }

    /// The rule with a level around `rule`, if expansion added `rule`.
    pub(super) fn owner(&self, rule: RuleId) -> Option<RuleId> {
        self.prec.level(rule).is_none().then_some(())?;
        let mut owner = rule;
        // Hidden rules that a grammar author wrote can form a cycle.
        for _ in 0..=self.parents.len() {
            owner = self.parents.get(&self.rules.get(owner)?.lhs)?.0;
            if self.prec.level(owner).is_some() {
                return Some(owner);
            }
        }
        None
    }

    fn starts(&self, rest: &[Symbol], token: SymbolId) -> (bool, bool) {
        self.first_follow
            .first_and_nullable(rest)
            .map_or((false, false), |(first, nullable)| {
                (first.contains(usize::from(token.0)), nullable)
            })
    }

    pub(super) fn shift_items<'b>(
        &'b self,
        source: &'b [(crate::canonical::Core, usize)],
        shifted: &'b [(crate::canonical::Core, usize)],
    ) -> ShiftItems<'b> {
        ShiftItems {
            source,
            shifted,
            rules: self.rules,
        }
    }
}
