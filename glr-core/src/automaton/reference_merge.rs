//! Join the canonical states that Tree-sitter joins.
//!
//! Whether two states fit together does not carry over to a third one. So the
//! result depends on the order in which states are compared, and two parse
//! stacks only meet where Tree-sitter lets them if that order is the same.
//! This follows `merge_compatible_states` of `minimize_parse_table`.

use super::merge::{Facts, Joined, LexicalInterference, Merger, assign};
use super::rows::{Row, Step};
use super::steps::StepPrecedences;
use super::twins::ItemShapes;
use adze_ir::{Grammar, SymbolId};
use indexmap::IndexMap;
use rustc_hash::{FxBuildHasher, FxHashMap};
use std::collections::{BTreeSet, VecDeque};

/// The keywords as Tree-sitter has them, each paired with the word. It leaves
/// out one if some state offers it beside a rival, but not the word.
pub(super) fn keywords(steps: &StepPrecedences, merger: &Merger<'_>) -> LexicalInterference {
    let mut keywords = steps.keywords.clone();
    if steps.rivals.is_empty() {
        return keywords;
    }
    for row in &merger.rows.rows {
        let offered: BTreeSet<_> = row
            .cells()
            .filter_map(|(column, _)| merger.symbols.get(column).copied())
            .collect();
        keywords.retain(|(keyword, word)| {
            !offered.contains(keyword)
                || offered.contains(word)
                || !(offered.iter()).any(|other| steps.rivals.contains(&(*keyword, *other)))
        });
    }
    keywords
}

/// The tokens that keep the end of the input out of a state. Tree-sitter asks
/// for those of the token that the lexer has as number 0, because its symbol
/// for the end has that number too.
pub(super) fn ends(
    grammar: &Grammar,
    steps: &StepPrecedences,
    interference: &LexicalInterference,
    eof: SymbolId,
) -> Vec<(SymbolId, SymbolId)> {
    // Tokens that only the scanner gives have no pattern.
    let mut tokens = steps.tokens.iter();
    let first = tokens.find(|token| grammar.tokens.contains_key(*token));
    interference
        .iter()
        .filter(|pair| Some(&pair.0) == first && !steps.harmless.contains(pair))
        .map(|(_, present)| (eof, *present))
        .collect()
}

/// Tree-sitter's state behind each canonical state.
pub(super) fn reference_states(
    grammar: &Grammar,
    precedences: &StepPrecedences,
    interference: &LexicalInterference,
    merger: &Merger<'_>,
) -> Vec<usize> {
    let shapes = ItemShapes::new(grammar, precedences);
    let facts = Facts::new(merger, interference);
    let rows = shared_rows(merger, &shapes);

    // Start with a group for each set of dotted rules.
    let mut by_core: IndexMap<Vec<u32>, Vec<usize>, FxBuildHasher> = IndexMap::default();
    for state in discovery_order(grammar, precedences, merger) {
        by_core
            .entry(shapes.core(merger, state))
            .or_default()
            .push(state);
    }
    let mut groups: Vec<Vec<usize>> = by_core.into_values().collect();
    let mut group_of = vec![0; merger.collection.len()];
    assign(&groups, &mut group_of);

    // The states that a group cannot keep become its last group. Later groups
    // see the change.
    let mut index = 0;
    while let Some(group) = groups.get_mut(index) {
        if group.len() > 1 {
            let (kept, moved) = split(std::mem::take(group), &group_of, &rows, &facts, merger);
            *group = kept;
            if !moved.is_empty() {
                let next = groups.len();
                for state in &moved {
                    if let Some(slot) = group_of.get_mut(*state) {
                        *slot = next;
                    }
                }
                groups.push(moved);
            }
        }
        index += 1;
    }
    merger.split_by_target(&mut groups, &mut group_of);
    group_of
}

/// All states, in the order in which Tree-sitter finds them.
fn discovery_order(
    grammar: &Grammar,
    precedences: &StepPrecedences,
    merger: &Merger<'_>,
) -> Vec<usize> {
    let mut places: FxHashMap<SymbolId, usize> = FxHashMap::default();
    for symbol in precedences.tokens.iter().chain(grammar.rules.keys()) {
        let next = places.len();
        places.entry(*symbol).or_insert(next);
    }
    let collection = merger.collection;
    let transitions: Vec<Vec<usize>> = (0..collection.shape_count())
        .map(|shape| {
            let symbols: Vec<_> = collection.symbols(shape).collect();
            let mut order: Vec<usize> = (0..symbols.len()).collect();
            order.sort_by_key(|at| {
                let place = symbols.get(*at).and_then(|symbol| places.get(symbol));
                place.copied().unwrap_or(usize::MAX)
            });
            order
        })
        .collect();
    let mut found = vec![false; collection.len()];
    let mut order = Vec::with_capacity(found.len());
    let mut queue = VecDeque::new();
    // The construction starts with the initial state. Others would only be
    // left over if nothing led to them.
    for root in 0..found.len() {
        let mut visit = |state: usize, queue: &mut VecDeque<usize>| {
            if let Some(found @ false) = found.get_mut(state) {
                *found = true;
                queue.push_back(state);
            }
        };
        visit(root, &mut queue);
        while let Some(state) = queue.pop_front() {
            order.push(state);
            let targets = collection.targets(state);
            let shape = collection.shape_of(state);
            let transitions = shape.and_then(|shape| transitions.get(shape));
            for target in transitions.into_iter().flatten() {
                if let Some(target) = targets.get(*target) {
                    visit(*target as usize, &mut queue);
                }
            }
        }
    }
    order
}

/// The rows, with one name for the rules that Tree-sitter reduces alike.
fn shared_rows(merger: &Merger<'_>, shapes: &ItemShapes) -> Vec<Row> {
    let rules = shapes.representatives();
    let named = |step: &Step| match step {
        Step::Reduce(rule) => {
            Step::Reduce(rules.get(usize::from(rule.0)).copied().unwrap_or(*rule))
        }
        other => *other,
    };
    let rows = merger.rows.rows.iter().map(|row| {
        let mut steps: Vec<_> = row
            .steps
            .iter()
            .map(|(at, step)| (*at, named(step)))
            .collect();
        steps.sort_unstable();
        steps.dedup();
        Row { steps }
    });
    rows.collect()
}

/// `split_state_id_groups` with `states_conflict`: those that stay, and those
/// that move out in the order of the first state that they conflict with.
fn split(
    group: Vec<usize>,
    group_of: &[usize],
    rows: &[Row],
    facts: &Facts,
    merger: &Merger<'_>,
) -> (Vec<usize>, Vec<usize>) {
    // Most states are alike, so compare each kind once.
    let mut kinds: IndexMap<(usize, Vec<usize>), Vec<usize>, FxBuildHasher> = IndexMap::default();
    for (place, state) in group.iter().enumerate() {
        let row = merger.rows.row_of.get(*state).copied().unwrap_or_default();
        let targets = merger.collection.targets(*state);
        let steps = rows.get(row).into_iter().flat_map(|row| &row.steps);
        let targets = steps.filter_map(|(_, step)| match step {
            Step::Shift(to) | Step::Repeat(to) => {
                group_of.get(*targets.get(*to as usize)? as usize).copied()
            }
            _ => None,
        });
        kinds
            .entry((row, targets.collect()))
            .or_default()
            .push(place);
    }
    if kinds.len() < 2 {
        return (group, Vec::new());
    }
    let known: Vec<(Row, Vec<usize>)> = kinds
        .into_iter()
        .map(|((row, targets), places)| {
            let mut targets = targets.into_iter().map(|target| target as u32);
            let steps = rows.get(row).into_iter().flat_map(|row| &row.steps);
            let steps = steps.map(|(column, step)| {
                let step = match step {
                    // Tree-sitter does not mind if one leads back to its state.
                    Step::Shift(_) | Step::Repeat(_) => {
                        Step::Shift(targets.next().unwrap_or_default())
                    }
                    other => *other,
                };
                (*column, step)
            });
            let steps = steps.collect();
            (Row { steps }, places)
        })
        .collect();

    let mut joined = Joined::new(facts);
    let mut kept: Vec<(&Row, usize)> = Vec::new();
    let mut stays = Vec::new();
    let mut moves = Vec::new();
    for (row, places) in &known {
        if joined.admit(row, facts.keeps_out(row)) {
            kept.push((row, places.first().copied().unwrap_or_default()));
            stays.extend(places);
            continue;
        }
        let first = kept.iter().find(|(known, _)| {
            let mut pair = Joined::new(facts);
            pair.admit(known, facts.keeps_out(known));
            !pair.admit(row, facts.keeps_out(row))
        });
        let first = first.map_or(0, |(_, place)| *place);
        moves.extend(places.iter().map(|place| (first, *place)));
    }
    stays.sort_unstable();
    moves.sort_unstable();
    let state = |place: usize| group.get(place).copied();
    (
        stays.into_iter().filter_map(state).collect(),
        moves.into_iter().filter_map(|(_, at)| state(at)).collect(),
    )
}
