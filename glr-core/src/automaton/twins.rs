//! Find the states that Tree-sitter would not tell apart.
//!
//! Its parse states forget the symbols of the children already read, unless
//! they carry a field or an alias, or a hidden child gives its fields to the
//! node. So `x: a b` and `x: c b` lead to the same
//! state after `b`, and its stacks join there. Adze keeps such states apart,
//! because each reduction has to name its rule. The runtime still needs to
//! know them to choose between unranked readings as Tree-sitter does.

use super::merge::{Facts, Groups, Joined, LexicalInterference, Merger, assign};
use super::rows::{Row, Step};
use super::steps::{Level, StepPrecedences};
use crate::{Action, ActionCell};
use adze_ir::{Associativity, FieldId, Grammar, Rule, RuleId, StateId, Symbol, SymbolId};
use indexmap::IndexMap;
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use std::ops::Range;

/// Numbers for items that Tree-sitter treats as one.
struct ItemShapes {
    /// For each item, how many children are read whose symbols count.
    counted: Vec<u16>,
    /// First number of each rule. The dot position is added to it.
    starts: Vec<usize>,
    shapes: Vec<u32>,
}

/// What Tree-sitter compares in an item.
#[derive(PartialEq, Eq, Hash)]
struct Shape<'a> {
    lhs: SymbolId,
    length: usize,
    dynamic: i16,
    steps: Vec<(Level, i8)>,
    read: Vec<(Option<FieldId>, Option<&'a str>)>,
    /// Whether a child already read is hidden and has fields. The symbols of
    /// those children then count too, which [`primary_states`] leaves to the
    /// runtime, because the automaton has joined such items.
    inherits: bool,
    rest: &'a [Symbol],
}

/// Hidden rules whose fields end up on the node around them.
pub(super) fn hidden_with_fields(
    grammar: &Grammar,
    precedences: &StepPrecedences,
) -> FxHashSet<SymbolId> {
    let hidden = |id| {
        precedences.repetitions.contains(&id)
            || grammar.supertypes.contains(&id)
            || (grammar.rule_names.get(&id)).is_some_and(|name| name.starts_with('_'))
    };
    let mut found = FxHashSet::default();
    loop {
        let before = found.len();
        for rule in grammar.all_rules().filter(|rule| hidden(rule.lhs)) {
            // A child with a name of its own keeps its fields.
            let aliases = grammar.alias_sequences.get(&rule.production_id);
            let inherits = rule.rhs.iter().enumerate().any(|(child, symbol)| {
                let alias = aliases.and_then(|row| row.aliases.get(child)?.as_deref());
                matches!(symbol, Symbol::NonTerminal(id)
                    if alias.is_none() && !grammar.supertypes.contains(id) && found.contains(id))
            });
            if !rule.fields.is_empty() || inherits {
                found.insert(rule.lhs);
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

/// Whether one of these children of `rule` is in `named`.
pub(super) fn inherits(named: &FxHashSet<SymbolId>, rule: &Rule, children: Range<usize>) -> bool {
    let children = rule.rhs.get(children).unwrap_or_default();
    (children.iter()).any(|child| matches!(child, Symbol::NonTerminal(id) if named.contains(id)))
}

impl ItemShapes {
    fn new(grammar: &Grammar, precedences: &StepPrecedences) -> Self {
        let mut numbers: FxHashMap<Shape<'_>, u32> = FxHashMap::default();
        let named = hidden_with_fields(grammar, precedences);
        let mut starts = Vec::new();
        let mut shapes = Vec::new();
        let mut counted = Vec::new();
        for rule in grammar.all_rules() {
            starts.push(shapes.len());
            let aliases = grammar.alias_sequences.get(&rule.production_id);
            let precedence = precedences.productions.get(&rule.production_id);
            // Tree-sitter reads each element of a repetition on its own, and
            // so does the replay of its choices. An element after others is
            // thus the same item as the first one.
            let skip = usize::from(precedences.continues(rule));
            for position in 0..=rule.rhs.len() {
                let read = (skip..position)
                    .map(|child| {
                        let mut fields = rule.fields.iter();
                        let field = fields.find(|(_, at)| *at == child).map(|(field, _)| *field);
                        let alias = aliases.and_then(|row| row.aliases.get(child));
                        let own = (rule.production_id, child);
                        let alias = alias.filter(|_| !precedences.default_aliases.contains(&own));
                        (field, alias.and_then(|alias| alias.as_deref()))
                    })
                    .collect();
                let shape = Shape {
                    lhs: rule.lhs,
                    length: rule.rhs.len() - skip,
                    dynamic: precedence.map_or(0, |production| production.dynamic),
                    // Of the steps already read, only the last one still
                    // ranks the item.
                    steps: precedence
                        .into_iter()
                        .flat_map(|production| &production.steps)
                        .skip(position.saturating_sub(1).max(skip))
                        .map(|(level, side)| match side {
                            Some(Associativity::Left) => (*level, 1),
                            Some(Associativity::Right) => (*level, -1),
                            _ => (*level, 0),
                        })
                        .collect(),
                    read,
                    inherits: inherits(&named, rule, skip..position),
                    rest: rule.rhs.get(position..).unwrap_or_default(),
                };
                counted.push(if shape.inherits {
                    (position - skip) as u16
                } else {
                    0
                });
                let next = numbers.len() as u32;
                shapes.push(*numbers.entry(shape).or_insert(next));
            }
        }
        starts.push(shapes.len());
        Self {
            starts,
            shapes,
            counted,
        }
    }

    fn counted(&self, rule: RuleId, position: usize) -> u16 {
        let start = self.starts.get(usize::from(rule.0)).copied();
        let item = start.and_then(|start| self.counted.get(start + position));
        item.copied().unwrap_or(0)
    }

    /// Items of the added start rule are not in the grammar and stay apart.
    fn number(&self, rule: RuleId, position: usize) -> u32 {
        let rows = self.starts.get(usize::from(rule.0)..);
        rows.and_then(|rows| match rows {
            [start, end, ..] => self.shapes.get(*start..*end)?.get(position),
            _ => None,
        })
        .copied()
        .unwrap_or(u32::MAX - u32::from(rule.0))
    }

    /// The first rule whose finished item has the same number, by rule.
    fn representatives(&self) -> Vec<RuleId> {
        let mut first: FxHashMap<Option<&u32>, RuleId> = FxHashMap::default();
        let ends = self.starts.iter().skip(1);
        (0u16..)
            .zip(ends)
            .map(|(rule, end)| {
                let finished = end.checked_sub(1).and_then(|last| self.shapes.get(last));
                *first.entry(finished).or_insert(RuleId(rule))
            })
            .collect()
    }
}

/// For each final state, the first one that Tree-sitter would not tell apart.
/// Behind these, for each state, how many children are read whose symbols it
/// would tell apart.
pub(super) fn primary_states(
    grammar: &Grammar,
    precedences: &StepPrecedences,
    interference: &LexicalInterference,
    merger: &Merger<'_>,
    groups: &Groups,
    (actions, gotos): (&[Vec<ActionCell>], &[Vec<StateId>]),
) -> Vec<u16> {
    let shapes = ItemShapes::new(grammar, precedences);
    let facts = Facts::new(merger, interference);
    let representatives = shapes.representatives();
    let rows: Vec<Row> = (0u16..)
        .zip(actions.iter().zip(gotos))
        .map(|(state, (actions, gotos))| row(StateId(state), actions, gotos, &representatives))
        .collect();

    // Candidates have the same items left to read.
    let mut candidates: IndexMap<Vec<u32>, Vec<usize>, FxBuildHasher> = IndexMap::default();
    for (state, canonical) in groups.first_members().enumerate() {
        let mut core: Vec<_> = merger
            .kernel(canonical)
            .map(|(rule, position)| shapes.number(rule, position))
            .collect();
        core.sort_unstable();
        core.dedup();
        candidates.entry(core).or_default().push(state);
    }

    // A state moves out if its row disagrees with an earlier one that stays.
    let mut twins = Vec::with_capacity(candidates.len());
    for mut rest in candidates.into_values() {
        while !rest.is_empty() {
            let mut joined = Joined::new(&facts);
            let (kept, moved): (Vec<_>, Vec<_>) = rest.into_iter().partition(|&state| {
                rows.get(state)
                    .is_none_or(|row| joined.admit(row, facts.keeps_out(row)))
            });
            twins.push(kept);
            rest = moved;
        }
    }

    // Twins also lead to twins. Each round only adds groups.
    let mut group_of = vec![0; rows.len()];
    loop {
        assign(&twins, &mut group_of);
        let before = twins.len();
        let mut next = Vec::with_capacity(before);
        for group in twins {
            if group.len() < 2 {
                next.push(group);
                continue;
            }
            let mut parts: IndexMap<Vec<usize>, Vec<usize>, FxBuildHasher> = IndexMap::default();
            for state in group {
                let targets = gotos.get(state).into_iter().flatten();
                let key = targets
                    .map(|target| match target.0 {
                        0 => usize::MAX,
                        to => group_of.get(usize::from(to)).copied().unwrap_or(usize::MAX),
                    })
                    .collect();
                parts.entry(key).or_default().push(state);
            }
            next.extend(parts.into_values());
        }
        twins = next;
        if twins.len() == before {
            break;
        }
    }

    let mut primary = vec![0; rows.len()];
    for group in &twins {
        let first = group.first().copied().unwrap_or_default() as u16;
        for &state in group {
            if let Some(slot) = primary.get_mut(state) {
                *slot = first;
            }
        }
    }
    let counted = groups.first_members().map(|canonical| {
        let kernel = merger.kernel(canonical);
        let counted = kernel.map(|(rule, position)| shapes.counted(rule, position));
        counted.max().unwrap_or(0)
    });
    primary.extend(counted);
    primary
}

/// What a state does, without the targets of its shifts and with one name for
/// rules that Tree-sitter reduces alike.
fn row(state: StateId, actions: &[ActionCell], gotos: &[StateId], rules: &[RuleId]) -> Row {
    let mut steps = Vec::new();
    for (column, cell) in actions.iter().enumerate() {
        let start = steps.len();
        let known = gotos.get(column).is_some_and(|target| target.0 != 0);
        steps.extend(cell.iter().filter_map(|action| {
            let step = match action {
                Action::Shift(to) if *to == state && !known => Step::Skip,
                Action::Shift(_) => Step::Shift(0),
                Action::Reduce(rule) => {
                    Step::Reduce(rules.get(usize::from(rule.0)).copied().unwrap_or(*rule))
                }
                Action::Accept => Step::Accept,
                _ => return None,
            };
            Some((column, step))
        }));
        if let Some(cell) = steps.get_mut(start..) {
            cell.sort_unstable();
        }
    }
    steps.dedup();
    Row { steps }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProductionPrecedence;
    use adze_ir::{ProductionId, builder::GrammarBuilder};

    /// Two rules `item = a b x` and `item = b b x`, with a level on one step of
    /// the second. The numbers of both items at each dot position.
    fn numbers(leveled: usize) -> Vec<(u32, u32)> {
        let mut grammar = GrammarBuilder::new("shapes")
            .token("a", "a")
            .token("b", "b")
            .token("x", "x")
            .rule("item", vec!["a", "b", "x"])
            .rule("item", vec!["b", "b", "x"])
            .start("item")
            .build();
        for (id, rule) in (0..).zip(grammar.rules.values_mut().flatten()) {
            rule.production_id = ProductionId(id);
        }
        let mut steps = vec![(Level::Unranked, None); 3];
        if let Some(step) = steps.get_mut(leveled) {
            step.0 = Level::Number(1);
        }
        let mut precedences = StepPrecedences::default();
        let ranked = ProductionPrecedence { steps, dynamic: 0 };
        let plain = ProductionPrecedence {
            steps: vec![(Level::Unranked, None); 3],
            dynamic: 0,
        };
        precedences.productions.insert(ProductionId(0), plain);
        precedences.productions.insert(ProductionId(1), ranked);
        let shapes = ItemShapes::new(&grammar, &precedences);
        let number = |rule, position| shapes.number(RuleId(rule), position);
        (0..=3).map(|at| (number(0, at), number(1, at))).collect()
    }

    #[test]
    fn a_level_counts_until_the_step_after_it_is_read() {
        let equal = |leveled| -> Vec<bool> {
            let numbers = numbers(leveled).into_iter();
            numbers.map(|(left, right)| left == right).collect()
        };
        assert_eq!(equal(3), [false, true, true, true]);
        assert_eq!(equal(0), [false, false, true, true]);
        assert_eq!(equal(1), [false, false, false, true]);
        assert_eq!(equal(2), [false, false, false, false]);
    }
}
