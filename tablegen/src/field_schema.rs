//! Canonical field/child semantic schema for grammars.
//!
//! The single authority for field cardinality and target-kind facts derived
//! from a (possibly normalized) grammar. Normalization replaces
//! `Optional`/`Repeat`/`Choice`/`Sequence` wrappers with auxiliary rules, so
//! a field bound to a helper non-terminal must be resolved back to its
//! origin shape; otherwise cardinality collapses to "mandatory singular"
//! and targets name the helper instead of the real children. The same
//! resolution applies to macro-generated `_`-prefixed helpers, which share
//! these shapes.
//!
//! Consumers (node-types JSON, typed CST accessors, document metadata,
//! query validation) must derive field facts through this module rather than
//! reimplementing cardinality analysis, so all projections agree on one
//! contract. Typed CST accessor shapes, document metadata, and query
//! validation migrate in follow-up slices; this module only declares and
//! computes the facts.

use adze_ir::{Grammar, Symbol, SymbolId};
use std::collections::{BTreeMap, HashMap};

/// Revision of the canonical field semantics transported by generated sidecars.
/// Increment when the meaning of emitted owner/cardinality/target facts changes.
pub const FIELD_SCHEMA_REVISION: u32 = 1;

/// Cardinality and target kinds for one field of one node kind.
///
/// `targets` holds leaf symbols only (terminals, non-terminals, externals):
/// helper wrappers are resolved away, never reported. Sorted deterministically
/// by (symbol kind, id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSemantics {
    /// True when every alternative provides the field in a non-optional position.
    pub required: bool,
    /// True when the field may appear more than once (repeat or multi-binding).
    pub multiple: bool,
    /// Deterministic union of admitted leaf target kinds across alternatives.
    pub targets: Vec<Symbol>,
}

/// Origin shape of a helper non-terminal produced by normalization or by
/// macro-generated wrappers.
///
/// Every variant has unambiguous formal semantics; anything else is
/// [`AuxShape::Opaque`] and keeps the legacy treat-as-leaf behavior rather
/// than a guessed decomposition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuxShape {
    /// `aux -> [aux, inner] | [Epsilon]` (either nesting order): zero or more.
    Repeat {
        /// The symbol repeated zero or more times.
        inner: Symbol,
    },
    /// `aux -> [aux, inner] | [inner]`: one or more.
    RepeatOne {
        /// The symbol repeated at least once.
        inner: Symbol,
    },
    /// Every alternative is a single symbol: exactly one of the members is
    /// admitted. An epsilon member makes the whole choice optional without
    /// contributing a target.
    Choice {
        /// The alternatives in grammar order, including any epsilon arm.
        members: Vec<Symbol>,
    },
    /// Not a recognized helper shape: treat the symbol as an opaque leaf.
    Opaque,
}

/// Classify the rules of one helper candidate.
///
/// Only single-symbol right-hand sides participate; anything else is opaque.
/// `self_id` guards against degenerate self-reference: a helper that can
/// only derive itself carries no observable child.
pub fn aux_shape(grammar: &Grammar, self_id: SymbolId) -> AuxShape {
    let Some(rules) = grammar.rules.get(&self_id) else {
        return AuxShape::Opaque;
    };
    if rules.is_empty() {
        return AuxShape::Opaque;
    }
    // Partition alternatives into single symbols (choice members) and the
    // two-symbol self-recursive form `aux -> [aux, inner] | [inner, aux]`.
    // Anything else (longer right-hand sides, non-self recursion) is not a
    // helper shape.
    let mut singles: Vec<Symbol> = Vec::with_capacity(rules.len());
    let mut recursive_inners: Vec<Symbol> = Vec::new();
    for rule in rules {
        match rule.rhs.as_slice() {
            [single] => singles.push(single.clone()),
            [first, second] => {
                if let Symbol::NonTerminal(id) = first
                    && *id == self_id
                {
                    recursive_inners.push(second.clone());
                    continue;
                }
                if let Symbol::NonTerminal(id) = second
                    && *id == self_id
                {
                    recursive_inners.push(first.clone());
                    continue;
                }
                return AuxShape::Opaque;
            }
            _ => return AuxShape::Opaque,
        }
    }
    if !recursive_inners.is_empty() {
        // Only the two canonical recursive shapes are representable.
        if recursive_inners.len() == 1 && singles.len() == 1 {
            if matches!(singles[0], Symbol::Epsilon) {
                return AuxShape::Repeat {
                    inner: recursive_inners.pop().expect("one inner"),
                };
            }
            let inner = recursive_inners.pop().expect("one inner");
            if singles[0] == inner {
                return AuxShape::RepeatOne { inner };
            }
        }
        return AuxShape::Opaque;
    }
    if singles.iter().any(|member| {
        matches!(
            member,
            Symbol::NonTerminal(id) if *id == self_id
        )
    }) {
        // A lone self-reference with no recursive alternative derives
        // nothing observable.
        return AuxShape::Opaque;
    }
    if singles.len() == 1 && !matches!(singles[0], Symbol::Epsilon) {
        // A single non-epsilon member is a transparent alias only when the
        // helper carries no name of its own; named rules keep their identity
        // and are handled by the caller (opaque here).
        return AuxShape::Opaque;
    }
    // Every remaining shape is a choice over its single-symbol members.
    // Epsilon members stay in the set so the choice itself records
    // optionality; resolving them contributes no targets.
    AuxShape::Choice { members: singles }
}

/// Cardinality and target kinds resolved for one symbol occurrence.
#[derive(Debug, Clone, Default)]
struct TargetSet {
    optional: bool,
    multiple: bool,
    targets: Vec<Symbol>,
}

impl TargetSet {
    fn leaf(symbol: &Symbol) -> Self {
        TargetSet {
            optional: false,
            multiple: false,
            targets: vec![symbol.clone()],
        }
    }

    fn empty_optional() -> Self {
        TargetSet {
            optional: true,
            multiple: false,
            targets: Vec::new(),
        }
    }

    fn union_into(&mut self, other: TargetSet) {
        self.optional |= other.optional;
        self.multiple |= other.multiple;
        for target in other.targets {
            if !self.targets.contains(&target) {
                self.targets.push(target);
            }
        }
    }
}

/// Apply the ABI's named-token rule before composing child cardinality.
/// Hidden regex and external tokens, like literals, never contribute a
/// named child. They can still be the value of an explicit field.
pub(crate) fn is_anonymous_target(grammar: &Grammar, symbol: &Symbol) -> bool {
    match symbol {
        Symbol::Terminal(id) => grammar.tokens.get(id).is_none_or(|token| {
            token.name.starts_with('_') || !matches!(token.pattern, adze_ir::TokenPattern::Regex(_))
        }),
        Symbol::External(id) => grammar
            .externals
            .iter()
            .any(|external| external.symbol_id == *id && external.name.starts_with('_')),
        _ => false,
    }
}

/// Resolve one field-position symbol to cardinality and leaf targets,
/// seeing through helper wrappers produced by normalization.
///
/// `visiting` guards against helper cycles: re-entering a helper being
/// resolved falls back to opaque rather than recursing forever.
/// Memoized transparent-rule resolutions for one top-level resolution.
/// Keyed by (symbol, anonymous-exclusion mode). An entry is stored only
/// when its computation took no cycle fallback, so cached results never
/// retain a fallback target borrowed from an enclosing `visiting` stack.
/// This keeps nested hidden-rule expansion linear instead of exponential.
#[derive(Default)]
struct ResolveCache {
    entries: HashMap<(SymbolId, bool), TargetSet>,
    cycle_fallbacks: usize,
}

fn resolve_symbol(grammar: &Grammar, symbol: &Symbol, visiting: &mut Vec<SymbolId>) -> TargetSet {
    resolve_symbol_inner(
        grammar,
        symbol,
        visiting,
        false,
        &mut ResolveCache::default(),
    )
}

/// Like [`resolve_symbol`], but anonymous tokens are excluded before
/// cardinality is composed, as `children` metadata describes only named
/// children without fields.
fn resolve_child_symbol(
    grammar: &Grammar,
    symbol: &Symbol,
    visiting: &mut Vec<SymbolId>,
) -> TargetSet {
    resolve_symbol_inner(
        grammar,
        symbol,
        visiting,
        true,
        &mut ResolveCache::default(),
    )
}

fn resolve_symbol_inner(
    grammar: &Grammar,
    symbol: &Symbol,
    visiting: &mut Vec<SymbolId>,
    exclude_anonymous: bool,
    cache: &mut ResolveCache,
) -> TargetSet {
    match symbol {
        Symbol::Epsilon => TargetSet::empty_optional(),
        Symbol::Optional(inner) => {
            let mut inner_set =
                resolve_symbol_inner(grammar, inner, visiting, exclude_anonymous, cache);
            inner_set.optional = true;
            inner_set
        }
        Symbol::Repeat(inner) => {
            let mut inner_set =
                resolve_symbol_inner(grammar, inner, visiting, exclude_anonymous, cache);
            if inner_set.targets.is_empty() {
                return TargetSet::empty_optional();
            }
            inner_set.optional = true;
            inner_set.multiple = true;
            inner_set
        }
        Symbol::RepeatOne(inner) => {
            let mut inner_set =
                resolve_symbol_inner(grammar, inner, visiting, exclude_anonymous, cache);
            if inner_set.targets.is_empty() {
                return TargetSet::empty_optional();
            }
            inner_set.multiple = true;
            inner_set
        }
        Symbol::Choice(choices) => {
            let mut combined = TargetSet {
                optional: false,
                multiple: false,
                targets: Vec::new(),
            };
            let mut any_branch = false;
            for choice in choices {
                any_branch = true;
                combined.union_into(resolve_symbol_inner(
                    grammar,
                    choice,
                    visiting,
                    exclude_anonymous,
                    cache,
                ));
            }
            if !any_branch {
                combined.optional = true;
            }
            combined
        }
        Symbol::Sequence(seq) => {
            if seq.is_empty() {
                return TargetSet::empty_optional();
            }
            let mut combined = TargetSet {
                // A sequence is absent only when every member is absent.
                optional: true,
                multiple: false,
                targets: Vec::new(),
            };
            let mut presentable = 0usize;
            for member in seq {
                let cardinality =
                    resolve_symbol_inner(grammar, member, visiting, exclude_anonymous, cache);
                // Members with no targets contribute no child, but a
                // recursive occurrence is a targetless marker for the
                // enclosing rule's targets: it still counts as present
                // (per its own optionality) and marks repetition, so a
                // recursive-only sequence is not treated as absent.
                if cardinality.targets.is_empty() {
                    combined.multiple |= cardinality.multiple;
                    if cardinality.multiple {
                        presentable += 1;
                        combined.optional &= cardinality.optional;
                    }
                    continue;
                }
                presentable += 1;
                combined.optional &= cardinality.optional;
                combined.multiple |= cardinality.multiple;
                for target in cardinality.targets {
                    if !combined.targets.contains(&target) {
                        combined.targets.push(target);
                    }
                }
            }
            if presentable == 0 {
                return TargetSet {
                    optional: true,
                    multiple: combined.multiple,
                    targets: Vec::new(),
                };
            }
            if presentable > 1 {
                combined.multiple = true;
            }
            combined
        }
        Symbol::Terminal(_) | Symbol::External(_) => {
            if exclude_anonymous && is_anonymous_target(grammar, symbol) {
                TargetSet::empty_optional()
            } else {
                TargetSet::leaf(symbol)
            }
        }
        Symbol::NonTerminal(id) => {
            if let Some(origin) = grammar.optional_origins.get(id) {
                // A transparent sequence can move an optional several edges
                // below the visible owner. Its present arm still contributes
                // only the field, even when the outer rule has no direct
                // optional-field record for this helper.
                if exclude_anonymous
                    && let Some(present) = grammar
                        .rules
                        .get(id)
                        .and_then(|rules| rules.get(origin.present_alternative))
                    && present.rhs.as_slice() == std::slice::from_ref(&origin.present)
                    && present.fields.iter().any(|(_, slot)| *slot == 0)
                {
                    return TargetSet::empty_optional();
                }
                if visiting.contains(id) {
                    cache.cycle_fallbacks += 1;
                    // The enclosing frame is already computing this helper's
                    // targets; a recursive occurrence adds repetition, not a
                    // leaf reference to a rule that gets no node type.
                    return TargetSet {
                        optional: false,
                        multiple: true,
                        targets: Vec::new(),
                    };
                }
                visiting.push(*id);
                let present = origin.present.clone();
                let mut resolved =
                    resolve_symbol_inner(grammar, &present, visiting, exclude_anonymous, cache);
                visiting.pop();
                resolved.optional = true;
                return resolved;
            }
            // Legacy facts without allocation-time provenance remain readable.
            // This classifier does not establish runtime projection capability.
            // Only transparent helpers are resolved through: unnamed rules
            // with a recognized helper shape, or explicitly hidden (`_`-prefixed)
            // rules with one. Named language rules keep their node identity:
            // the runtime tree really contains that node.
            // Declared supertypes keep their identity even when hidden:
            // their node type is emitted, so references to them are not
            // dangling and must not be expanded away.
            if grammar.supertypes.contains(id) {
                return TargetSet::leaf(symbol);
            }
            let transparent = match grammar.rule_names.get(id) {
                None => true,
                Some(name) => name.starts_with('_'),
            };
            if !transparent {
                return TargetSet::leaf(symbol);
            }
            if visiting.contains(id) {
                cache.cycle_fallbacks += 1;
                // As above: recursion into a transparent rule contributes
                // the enclosing frame's targets with repetition, never a
                // dangling leaf for a hidden rule with no node type. A
                // declared supertype or named rule never reaches here: it
                // returns as a leaf before this guard.
                return TargetSet {
                    optional: false,
                    multiple: true,
                    targets: Vec::new(),
                };
            }
            if let Some(cached) = cache.entries.get(&(*id, exclude_anonymous)) {
                return cached.clone();
            }
            let fallbacks_before = cache.cycle_fallbacks;
            let resolved = match aux_shape(grammar, *id) {
                AuxShape::Opaque => {
                    // Hidden rules never create a node, so a multi-symbol
                    // or single-symbol hidden rule must be expanded through
                    // its right-hand sides instead of being emitted as a
                    // dangling leaf reference. The `visiting` check above
                    // keeps cycles from recursing forever.
                    // Fielded positions are hoisted to the parent as
                    // fields (see `hoisted_field_targets`); they must not
                    // be counted as unfielded children or as targets of
                    // an enclosing field, so drop them from the expansion.
                    let alternatives: Vec<Vec<Symbol>> = grammar
                        .rules
                        .get(id)
                        .map(|rules| {
                            rules
                                .iter()
                                .map(|rule| {
                                    rule.rhs
                                        .iter()
                                        .enumerate()
                                        .filter(|(idx, _)| !rule.fields.iter().any(|f| f.1 == *idx))
                                        .map(|(_, sym)| sym.clone())
                                        .collect()
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if alternatives.is_empty() {
                        return TargetSet::leaf(symbol);
                    }
                    visiting.push(*id);
                    let mut combined = TargetSet {
                        optional: false,
                        multiple: false,
                        targets: Vec::new(),
                    };
                    for rhs in &alternatives {
                        combined.union_into(resolve_symbol_inner(
                            grammar,
                            &Symbol::Sequence(rhs.clone()),
                            visiting,
                            exclude_anonymous,
                            cache,
                        ));
                    }
                    visiting.pop();
                    combined
                }
                AuxShape::Repeat { inner } | AuxShape::RepeatOne { inner } => {
                    // Both repeat shapes have one base arm and one step.
                    // A fielded slot is hoisted separately. Only unbound
                    // items can contribute to a parent child/field target.
                    let mut base_item = false;
                    let mut step_item = false;
                    let mut recurs = false;
                    for rule in grammar.rules.get(id).into_iter().flatten() {
                        let unbound = |slot| !rule.fields.iter().any(|f| f.1 == slot);
                        match rule.rhs.as_slice() {
                            [base] => base_item = *base != Symbol::Epsilon && unbound(0),
                            [first, _] => {
                                let item = usize::from(*first == Symbol::NonTerminal(*id));
                                step_item = unbound(item);
                                recurs = unbound(1 - item);
                            }
                            _ => {}
                        }
                    }
                    if !base_item && !step_item {
                        return TargetSet::empty_optional();
                    }
                    visiting.push(*id);
                    let mut resolved =
                        resolve_symbol_inner(grammar, &inner, visiting, exclude_anonymous, cache);
                    visiting.pop();
                    if resolved.targets.is_empty() {
                        return TargetSet::empty_optional();
                    }
                    resolved.optional |= !base_item || (!recurs && !step_item);
                    resolved.multiple |= recurs && step_item;
                    resolved
                }
                AuxShape::Choice { members } => {
                    if members.is_empty() {
                        return TargetSet::empty_optional();
                    }
                    // Single-symbol alternatives that bind their symbol
                    // to a field are hoisted as fields, not children.
                    let fielded_flags: Vec<bool> = grammar
                        .rules
                        .get(id)
                        .map(|rules| {
                            rules
                                .iter()
                                .filter(|rule| rule.rhs.len() == 1)
                                .map(|rule| rule.fields.iter().any(|f| f.1 == 0))
                                .collect()
                        })
                        .unwrap_or_default();
                    visiting.push(*id);
                    let mut combined = TargetSet {
                        optional: false,
                        multiple: false,
                        targets: Vec::new(),
                    };
                    for (idx, member) in members.iter().enumerate() {
                        if fielded_flags.get(idx).copied().unwrap_or(false) {
                            // This alternative contributes only a named
                            // binding. No unfielded child is required.
                            combined.optional = true;
                            continue;
                        }
                        combined.union_into(resolve_symbol_inner(
                            grammar,
                            member,
                            visiting,
                            exclude_anonymous,
                            cache,
                        ));
                    }
                    visiting.pop();
                    combined
                }
            };
            if cache.cycle_fallbacks == fallbacks_before {
                cache
                    .entries
                    .insert((*id, exclude_anonymous), resolved.clone());
            }
            resolved
        }
    }
}

/// Merge `other` into `acc` as co-occurring bindings within one
/// alternative: a field bound twice is multiple, and it is optional only
/// when every binding is optional.
fn merge_within_alternative(
    acc: &mut BTreeMap<String, TargetSet>,
    other: BTreeMap<String, TargetSet>,
) {
    for (name, set) in other {
        match acc.get_mut(&name) {
            Some(existing) => {
                existing.optional &= set.optional;
                existing.multiple = true;
                for target in set.targets {
                    if !existing.targets.contains(&target) {
                        existing.targets.push(target);
                    }
                }
            }
            None => {
                acc.insert(name, set);
            }
        }
    }
}

/// Combine per-alternative maps: a field is optional when any alternative
/// lacks it or admits it optionally, and multiple when any does repeatedly.
fn combine_across_alternatives(
    alternatives: Vec<BTreeMap<String, TargetSet>>,
) -> BTreeMap<String, TargetSet> {
    let total = alternatives.len();
    let mut names: Vec<String> = Vec::new();
    for alt in &alternatives {
        for name in alt.keys() {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
    }
    let mut combined = BTreeMap::new();
    for name in names {
        let mut present = 0usize;
        let mut set = TargetSet {
            optional: false,
            multiple: false,
            targets: Vec::new(),
        };
        for alt in &alternatives {
            if let Some(alt_set) = alt.get(&name) {
                present += 1;
                set.optional |= alt_set.optional;
                set.multiple |= alt_set.multiple;
                for target in &alt_set.targets {
                    if !set.targets.contains(target) {
                        set.targets.push(target.clone());
                    }
                }
            }
        }
        if present < total {
            set.optional = true;
        }
        combined.insert(name, set);
    }
    combined
}

/// Fields hoisted from transparent hidden rules reachable through
/// `symbol`, with cardinality composed across hidden alternatives.
///
/// Hidden rules create no node, so tree-sitter splices their fielded
/// children into the parent under the hidden rule's own field names.
/// Visible rules and declared supertypes keep their fields to themselves.
fn hoisted_field_targets(
    grammar: &Grammar,
    symbol: &Symbol,
    visiting: &mut Vec<SymbolId>,
) -> BTreeMap<String, TargetSet> {
    match symbol {
        Symbol::Epsilon | Symbol::Terminal(_) | Symbol::External(_) => BTreeMap::new(),
        Symbol::Optional(inner) => {
            let mut map = hoisted_field_targets(grammar, inner, visiting);
            for set in map.values_mut() {
                set.optional = true;
            }
            map
        }
        Symbol::Repeat(inner) => {
            let mut map = hoisted_field_targets(grammar, inner, visiting);
            for set in map.values_mut() {
                set.optional = true;
                if !set.targets.is_empty() {
                    set.multiple = true;
                }
            }
            map
        }
        Symbol::RepeatOne(inner) => {
            let mut map = hoisted_field_targets(grammar, inner, visiting);
            for set in map.values_mut() {
                if !set.targets.is_empty() {
                    set.multiple = true;
                }
            }
            map
        }
        Symbol::Choice(choices) => {
            let alternatives = choices
                .iter()
                .map(|choice| hoisted_field_targets(grammar, choice, visiting))
                .collect();
            combine_across_alternatives(alternatives)
        }
        Symbol::Sequence(seq) => {
            let mut acc = BTreeMap::new();
            for member in seq {
                let nested = hoisted_field_targets(grammar, member, visiting);
                merge_within_alternative(&mut acc, nested);
            }
            acc
        }
        Symbol::NonTerminal(id) => {
            if grammar.supertypes.contains(id) {
                return BTreeMap::new();
            }
            let transparent = match grammar.rule_names.get(id) {
                None => true,
                Some(name) => name.starts_with('_'),
            };
            if !transparent || visiting.contains(id) {
                return BTreeMap::new();
            }
            let Some(rules) = grammar.rules.get(id) else {
                return BTreeMap::new();
            };
            visiting.push(*id);
            let mut alternatives = Vec::with_capacity(rules.len());
            for rule in rules {
                let mut alt_map = BTreeMap::new();
                for (field_id, position) in &rule.fields {
                    let (Some(field_name), Some(field_symbol)) =
                        (grammar.fields.get(field_id), rule.rhs.get(*position))
                    else {
                        continue;
                    };
                    let mut resolve_visiting = Vec::new();
                    let resolved = resolve_symbol(grammar, field_symbol, &mut resolve_visiting);
                    merge_within_alternative(
                        &mut alt_map,
                        BTreeMap::from([(field_name.clone(), resolved)]),
                    );
                }
                for member in &rule.rhs {
                    let nested = hoisted_field_targets(grammar, member, visiting);
                    merge_within_alternative(&mut alt_map, nested);
                }
                // Visiting cuts a transparent self-edge to bound traversal.
                // Every field emitted on this recursive branch can occur
                // again in the same visible owner. Keep requiredness tied
                // to the separate base/empty alternative.
                if rule.rhs.contains(&Symbol::NonTerminal(*id)) {
                    for set in alt_map.values_mut() {
                        set.multiple = true;
                    }
                }
                alternatives.push(alt_map);
            }
            visiting.pop();
            combine_across_alternatives(alternatives)
        }
    }
}

/// Preserve the legacy JSON delimited-list facts (#1061). This producer
/// binds the first item directly and reuses its field on the delimiter
/// sequence, without allocating a repeat-field origin. This check never
/// projects a target through the recursive auxiliary.
fn legacy_delimited_tail(grammar: &Grammar, rule: &adze_ir::Rule, name: &str) -> bool {
    let [first, tail @ Symbol::NonTerminal(id)] = rule.rhs.as_slice() else {
        return false;
    };
    let [(field, 0)] = rule.fields.as_slice() else {
        return false;
    };
    if grammar.fields.get(field).map(String::as_str) != Some(name)
        || grammar
            .repeat_field_origins
            .iter()
            .any(|origin| origin.entry_helper() == *id)
    {
        return false;
    }
    let Some([empty, recursive]) = grammar.rules.get(id).map(Vec::as_slice) else {
        return false;
    };
    let [head, Symbol::NonTerminal(sequence)] = recursive.rhs.as_slice() else {
        return false;
    };
    let Some([item]) = grammar.rules.get(sequence).map(Vec::as_slice) else {
        return false;
    };
    empty.rhs.is_empty()
        && head == tail
        && item.fields == [(*field, 1)]
        && matches!(item.rhs.as_slice(), [_, target] if target == first)
}

/// Compute canonical field semantics for every rule left-hand side that
/// carries fields.
///
/// A field is required only when every alternative provides it in a
/// non-optional position; it is multiple when any alternative binds it more
/// than once or through a repetition. Target kinds are the deterministic
/// union across alternatives and choice members. Within one alternative, a
/// mandatory occurrence plus an optional occurrence still guarantees
/// presence (per-alternative AND, not OR).
pub fn field_semantics_for_grammar(
    grammar: &Grammar,
) -> BTreeMap<SymbolId, BTreeMap<String, FieldSemantics>> {
    field_semantics_with_hoists(grammar, |_, _| {})
}

/// Record alternatives with a binding contributed by a hidden rule.
/// The merged facts alone cannot distinguish omission from an unencoded
/// path to the same field through another alternative.
pub(crate) fn field_semantics_with_hoists(
    grammar: &Grammar,
    mut record_hoist: impl FnMut(SymbolId, usize),
) -> BTreeMap<SymbolId, BTreeMap<String, FieldSemantics>> {
    let mut per_owner: BTreeMap<SymbolId, BTreeMap<String, FieldSemantics>> = BTreeMap::new();

    for (lhs, rules) in &grammar.rules {
        // Skip helper non-terminals without their own rule name: their
        // facts belong to the field that references them, not to a public
        // node type. Named rules keep their identity even when they match
        // a helper shape.
        let is_helper = !grammar.rule_names.contains_key(lhs)
            && !matches!(aux_shape(grammar, *lhs), AuxShape::Opaque);
        if is_helper || grammar.optional_origins.contains_key(lhs) {
            continue;
        }
        let mut field_facts: HashMap<String, OwnerFieldFacts> = HashMap::new();
        for (alternative, rule) in rules.iter().enumerate() {
            let mut source_fields = rule.fields.clone();
            for origin in &grammar.optional_field_origins {
                if origin.source_rule.owner == *lhs
                    && origin.source_rule.alternative == alternative
                    && rule.rhs.get(origin.lowered_rhs_position)
                        == Some(&Symbol::NonTerminal(origin.helper))
                {
                    let binding = (origin.field, origin.lowered_rhs_position);
                    if !source_fields.contains(&binding) {
                        source_fields.push(binding);
                    }
                }
            }
            // Combine occurrences within one alternative before combining
            // alternatives: a mandatory plus an optional occurrence in the
            // same rule still guarantees presence.
            let mut per_rule: HashMap<String, Vec<TargetSet>> = HashMap::new();
            for (field_id, position) in &source_fields {
                let (Some(field_name), Some(symbol)) =
                    (grammar.fields.get(field_id), rule.rhs.get(*position))
                else {
                    continue;
                };
                let mut visiting = Vec::new();
                let resolved = resolve_symbol(grammar, symbol, &mut visiting);
                per_rule
                    .entry(field_name.clone())
                    .or_default()
                    .push(resolved);
            }
            // A retained carrier can expose its own field through a
            // hidden rule as well as through the direct binding. Match
            // both the slot and name before suppressing that duplicate.
            for (position, symbol) in rule.rhs.iter().enumerate() {
                let nested = hoisted_field_targets(grammar, symbol, &mut Vec::new());
                for (field_name, set) in nested {
                    if source_fields.iter().any(|(field, slot)| {
                        *slot == position && grammar.fields.get(field) == Some(&field_name)
                    }) || (rules.len() == 1
                        && position == 1
                        && legacy_delimited_tail(grammar, rule, &field_name))
                    {
                        continue;
                    }
                    record_hoist(*lhs, alternative);
                    per_rule.entry(field_name).or_default().push(set);
                }
            }
            for (field_name, cards) in per_rule {
                let rule_optional = cards.iter().all(|card| card.optional);
                let rule_multiple = cards.len() > 1 || cards.iter().any(|card| card.multiple);
                let facts = field_facts.entry(field_name).or_default();
                facts.present_in_alternatives += 1;
                facts.multiple |= rule_multiple;
                facts.optional |= rule_optional;
                for card in &cards {
                    for target in &card.targets {
                        if !facts.targets.contains(target) {
                            facts.targets.push(target.clone());
                        }
                    }
                }
            }
        }
        let fields = field_facts
            .into_iter()
            .map(|(field_name, mut facts)| {
                facts.targets.sort_by_key(target_sort_key);
                let required = facts.present_in_alternatives == rules.len() && !facts.optional;
                (
                    field_name,
                    FieldSemantics {
                        required,
                        multiple: facts.multiple,
                        targets: facts.targets,
                    },
                )
            })
            .collect();
        per_owner.insert(*lhs, fields);
    }

    per_owner
}

/// Canonical non-field child semantics for every owner.
///
/// Children are RHS positions not bound to a field (including positions
/// bound through an optional-field origin). Cardinality composes like
/// field semantics: required only when every alternative provides a
/// non-optional child, multiple when any alternative can yield more than
/// one child (a repeat carrier or several child positions). Owners with
/// no observable child are omitted.
pub fn child_semantics_for_grammar(grammar: &Grammar) -> BTreeMap<SymbolId, FieldSemantics> {
    let mut per_owner = BTreeMap::new();
    for (lhs, rules) in &grammar.rules {
        let is_helper = !grammar.rule_names.contains_key(lhs)
            && !matches!(aux_shape(grammar, *lhs), AuxShape::Opaque);
        if is_helper || grammar.optional_origins.contains_key(lhs) {
            continue;
        }
        let mut facts = OwnerFieldFacts::default();
        let mut present = 0usize;
        for (alternative, rule) in rules.iter().enumerate() {
            let mut field_positions: Vec<usize> = rule.fields.iter().map(|(_, pos)| *pos).collect();
            for origin in &grammar.optional_field_origins {
                if origin.source_rule.owner == *lhs
                    && origin.source_rule.alternative == alternative
                    && rule.rhs.get(origin.lowered_rhs_position)
                        == Some(&Symbol::NonTerminal(origin.helper))
                    && !field_positions.contains(&origin.lowered_rhs_position)
                {
                    field_positions.push(origin.lowered_rhs_position);
                }
            }
            let mut cards = Vec::new();
            for (position, symbol) in rule.rhs.iter().enumerate() {
                if field_positions.contains(&position) {
                    continue;
                }
                let mut visiting = Vec::new();
                let resolved = resolve_child_symbol(grammar, symbol, &mut visiting);
                if !resolved.targets.is_empty() {
                    cards.push(resolved);
                }
            }
            if cards.is_empty() {
                continue;
            }
            present += 1;
            facts.optional |= cards.iter().all(|card| card.optional);
            if cards.len() > 1 || cards.iter().any(|card| card.multiple) {
                facts.multiple = true;
            }
            for card in &cards {
                for target in &card.targets {
                    if !facts.targets.contains(target) {
                        facts.targets.push(target.clone());
                    }
                }
            }
        }
        if facts.targets.is_empty() {
            continue;
        }
        facts.targets.sort_by_key(target_sort_key);
        per_owner.insert(
            *lhs,
            FieldSemantics {
                required: present == rules.len() && !facts.optional,
                multiple: facts.multiple,
                targets: facts.targets,
            },
        );
    }
    per_owner
}

/// Deterministic subtype targets for each declared supertype.
///
/// Each alternative of a supertype rule contributes its resolved leaf
/// targets; a supertype never lists itself. The result is the transitive
/// closure: when an alternative is itself a declared supertype, that
/// supertype's targets are included as well (keeping the intermediate
/// supertype), so a leaf reached through nested supertypes is a subtype
/// of every ancestor. Expansion is cycle-safe. Supertypes with no
/// resolved target are omitted.
pub fn subtype_semantics_for_grammar(grammar: &Grammar) -> BTreeMap<SymbolId, Vec<Symbol>> {
    let mut direct: BTreeMap<SymbolId, Vec<Symbol>> = BTreeMap::new();
    for supertype in &grammar.supertypes {
        let Some(rules) = grammar.rules.get(supertype) else {
            continue;
        };
        let mut targets: Vec<Symbol> = Vec::new();
        for rule in rules {
            for symbol in &rule.rhs {
                let mut visiting = Vec::new();
                let resolved = resolve_symbol(grammar, symbol, &mut visiting);
                for target in resolved.targets {
                    if !matches!(&target, Symbol::NonTerminal(id) if id == supertype)
                        && !targets.contains(&target)
                    {
                        targets.push(target);
                    }
                }
            }
        }
        if !targets.is_empty() {
            direct.insert(*supertype, targets);
        }
    }
    let mut per_supertype = BTreeMap::new();
    for supertype in direct.keys() {
        let mut targets: Vec<Symbol> = Vec::new();
        let mut expanded: Vec<SymbolId> = Vec::new();
        let mut stack: Vec<Symbol> = direct[supertype].clone();
        while let Some(target) = stack.pop() {
            if matches!(&target, Symbol::NonTerminal(id) if id == supertype)
                || targets.contains(&target)
            {
                continue;
            }
            targets.push(target.clone());
            if let Symbol::NonTerminal(id) = &target
                && direct.contains_key(id)
                && !expanded.contains(id)
            {
                expanded.push(*id);
                stack.extend(direct[id].iter().cloned());
            }
        }
        targets.sort_by_key(target_sort_key);
        if !targets.is_empty() {
            per_supertype.insert(*supertype, targets);
        }
    }
    per_supertype
}

/// Deterministic ordering for leaf target symbols.
fn target_sort_key(symbol: &Symbol) -> (u8, u16) {
    match symbol {
        Symbol::Terminal(id) => (0, id.0),
        Symbol::NonTerminal(id) => (1, id.0),
        Symbol::External(id) => (2, id.0),
        _ => (3, u16::MAX),
    }
}

/// Accumulated facts for one field across one owner's alternatives.
#[derive(Debug, Default)]
struct OwnerFieldFacts {
    present_in_alternatives: usize,
    optional: bool,
    multiple: bool,
    targets: Vec<Symbol>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::{FieldId, ProductionId, Rule, Token, TokenPattern};

    fn token(name: &str, pattern: TokenPattern) -> Token {
        Token {
            name: name.to_string(),
            pattern,
            fragile: false,
        }
    }

    fn term(id: u16) -> Symbol {
        Symbol::Terminal(SymbolId(id))
    }

    fn add_rule(
        grammar: &mut Grammar,
        pid: &mut u16,
        lhs: u16,
        rhs: Vec<Symbol>,
        fields: Vec<(FieldId, usize)>,
    ) {
        grammar.add_rule(Rule {
            lhs: SymbolId(lhs),
            rhs,
            precedence: None,
            associativity: None,
            fields,
            production_id: ProductionId(*pid),
        });
        *pid += 1;
    }

    #[test]
    fn test_hidden_tokens_never_require_named_children_or_hide_fields() {
        let mut grammar = Grammar::new("hidden".into());
        grammar.tokens.insert(
            SymbolId(1),
            token("_num", TokenPattern::Regex(r"\d+".into())),
        );
        grammar.tokens.insert(
            SymbolId(2),
            token("word", TokenPattern::Regex("[a-z]+".into())),
        );
        grammar.externals.push(adze_ir::ExternalToken {
            name: "_indent".into(),
            symbol_id: SymbolId(3),
        });
        grammar.fields.insert(FieldId(1), "value".into());
        for (id, name) in [(10, "number"), (11, "choice"), (12, "field")] {
            grammar.rule_names.insert(SymbolId(id), name.into());
        }
        let mut pid = 0;
        add_rule(&mut grammar, &mut pid, 10, vec![term(1)], vec![]);
        add_rule(
            &mut grammar,
            &mut pid,
            11,
            vec![term(1), Symbol::External(SymbolId(3))],
            vec![],
        );
        add_rule(&mut grammar, &mut pid, 11, vec![term(2)], vec![]);
        add_rule(
            &mut grammar,
            &mut pid,
            12,
            vec![term(1)],
            vec![(FieldId(1), 0)],
        );

        grammar.rule_names.insert(SymbolId(13), "indent".into());
        add_rule(
            &mut grammar,
            &mut pid,
            13,
            vec![Symbol::External(SymbolId(3))],
            vec![(FieldId(1), 0)],
        );

        let children = child_semantics_for_grammar(&grammar);
        assert!(!children.contains_key(&SymbolId(10)));
        assert_eq!(
            children[&SymbolId(11)],
            FieldSemantics {
                required: false,
                multiple: false,
                targets: vec![term(2)],
            }
        );
        let fields = field_semantics_for_grammar(&grammar);
        assert_eq!(
            fields[&SymbolId(12)]["value"],
            FieldSemantics {
                required: true,
                multiple: false,
                targets: vec![term(1)],
            }
        );
        let json = crate::NodeTypesGenerator::new(&grammar).generate().unwrap();
        let types: serde_json::Value = serde_json::from_str(&json).unwrap();
        let number = types
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["type"] == "number")
            .unwrap();
        assert!(number.get("children").is_none(), "{number}");
        for (owner, hidden) in [("field", "_num"), ("indent", "_indent")] {
            let row = types
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["type"] == owner)
                .unwrap();
            assert!(row.get("children").is_none(), "{row}");
            assert_eq!(
                row["fields"]["value"],
                serde_json::json!({
                    "required": true,
                    "multiple": false,
                    "types": [{"type": hidden, "named": false}]
                }),
                "{owner}"
            );
        }
    }

    /// Six-shape acceptance grammar. Field ids: 1 = value, 2 = items,
    /// 3 = maybe. Rules: 10 = start, 11 = item, 12 = pair, 13 = opts,
    /// 14 = pick. An alias marks the word alternative of `item` without
    /// changing its field facts.
    fn acceptance_grammar() -> Grammar {
        let mut grammar = Grammar::new("acceptance".to_string());
        for (id, name, pattern) in [
            (1u16, "num", TokenPattern::Regex(r"\d+".to_string())),
            (2, "word", TokenPattern::Regex(r"[a-z]+".to_string())),
            (3, "plus", TokenPattern::String("+".to_string())),
            (4, "semi", TokenPattern::String(";".to_string())),
        ] {
            grammar.tokens.insert(SymbolId(id), token(name, pattern));
        }
        for (id, name) in [
            (10u16, "start"),
            (11, "item"),
            (12, "pair"),
            (13, "opts"),
            (14, "pick"),
        ] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
        }
        grammar.fields.insert(FieldId(2), "items".to_string());
        grammar.fields.insert(FieldId(3), "maybe".to_string());
        grammar.fields.insert(FieldId(1), "value".to_string());
        let mut pid = 0u16;
        // start -> item (field value on the single child).
        add_rule(
            &mut grammar,
            &mut pid,
            10,
            vec![Symbol::NonTerminal(SymbolId(11))],
            vec![(FieldId(1), 0)],
        );
        // item -> num | word (same-named field, different target kinds).
        add_rule(
            &mut grammar,
            &mut pid,
            11,
            vec![term(1)],
            vec![(FieldId(1), 0)],
        );
        add_rule(
            &mut grammar,
            &mut pid,
            11,
            vec![term(2)],
            vec![(FieldId(1), 0)],
        );
        // pair -> Sequence(item, item?) plus (mandatory + optional same field
        // in one alternative; the trailing plain child is unfielded).
        add_rule(
            &mut grammar,
            &mut pid,
            12,
            vec![
                Symbol::Sequence(vec![
                    Symbol::NonTerminal(SymbolId(11)),
                    Symbol::Optional(Box::new(Symbol::NonTerminal(SymbolId(11)))),
                ]),
                term(3),
            ],
            vec![(FieldId(1), 0)],
        );
        // opts -> word* (zero or more repeated children).
        add_rule(
            &mut grammar,
            &mut pid,
            13,
            vec![Symbol::Repeat(Box::new(term(2)))],
            vec![(FieldId(2), 0)],
        );
        // pick -> (num | word) (choice alternatives).
        add_rule(
            &mut grammar,
            &mut pid,
            14,
            vec![Symbol::Choice(vec![term(1), term(2)])],
            vec![(FieldId(1), 0)],
        );
        // seqfield -> semi word num with a field on the sequence: the field
        // fans out to both sequence members after normalization.
        grammar
            .rule_names
            .insert(SymbolId(15), "seqfield".to_string());
        add_rule(
            &mut grammar,
            &mut pid,
            15,
            vec![term(4), Symbol::Sequence(vec![term(1), term(2)])],
            vec![(FieldId(3), 0), (FieldId(1), 1)],
        );
        // A visible alias distinct from grammar identity on item's word
        // alternative (the second item rule): field facts must be unaffected.
        grammar.alias_sequences.insert(
            ProductionId(2),
            adze_ir::AliasSequence {
                aliases: vec![Some("word_alias".to_string())],
            },
        );
        grammar.set_start_symbol(SymbolId(10));
        grammar
    }

    fn normalized_acceptance_grammar() -> Grammar {
        let mut grammar = acceptance_grammar();
        grammar
            .try_normalize()
            .expect("acceptance grammar normalizes");
        grammar.validate().expect("normalized grammar validates");
        grammar
    }

    fn field<'g>(
        schema: &'g BTreeMap<SymbolId, BTreeMap<String, FieldSemantics>>,
        owner: u16,
        name: &str,
    ) -> &'g FieldSemantics {
        schema
            .get(&SymbolId(owner))
            .unwrap_or_else(|| panic!("owner {owner} must have field facts"))
            .get(name)
            .unwrap_or_else(|| panic!("field {name} must exist on owner {owner}"))
    }

    #[test]
    fn test_resolved_targets_reference_no_helpers() {
        let grammar = normalized_acceptance_grammar();
        // Every field bound to a helper must resolve to a non-opaque shape.
        let schema = field_semantics_for_grammar(&grammar);
        let pair_value = field(&schema, 12, "value");
        assert!(
            pair_value
                .targets
                .iter()
                .all(|target| matches!(target, Symbol::Terminal(_) | Symbol::NonTerminal(_))),
            "resolved targets must be leaf symbols, got {:?}",
            pair_value.targets
        );
        // No field may name a helper rule id as its target kind.
        for (owner, fields) in &schema {
            for (name, semantics) in fields {
                for target in &semantics.targets {
                    if let Symbol::NonTerminal(id) = target {
                        assert!(
                            grammar.rule_names.contains_key(id),
                            "owner {owner:?} field {name}: target {target:?} must be a named rule or leaf, not an anonymous helper"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn test_normalized_item_field_unions_alternative_targets() {
        let schema = field_semantics_for_grammar(&normalized_acceptance_grammar());
        let value = field(&schema, 11, "value");
        assert!(value.required, "present in every alternative");
        assert!(!value.multiple, "single binding per alternative");
        assert_eq!(value.targets, vec![term(1), term(2)]);
    }

    #[test]
    fn test_normalized_pair_field_stays_present_through_optional() {
        let schema = field_semantics_for_grammar(&normalized_acceptance_grammar());
        let value = field(&schema, 12, "value");
        assert!(
            value.required,
            "mandatory occurrence guarantees presence: {value:?}"
        );
        assert!(value.multiple, "expanded sequence binds more than once");
        // The aux helper resolves to the item rule, not a generated id.
        assert_eq!(value.targets, vec![Symbol::NonTerminal(SymbolId(11))]);
    }

    #[test]
    fn test_normalized_repeat_field_is_optional_and_multiple() {
        let schema = field_semantics_for_grammar(&normalized_acceptance_grammar());
        let items = field(&schema, 13, "items");
        assert!(!items.required, "zero repetitions admit absence");
        assert!(items.multiple, "repetition admits several children");
        assert_eq!(items.targets, vec![term(2)]);
    }

    #[test]
    fn test_normalized_choice_field_covers_all_targets() {
        let schema = field_semantics_for_grammar(&normalized_acceptance_grammar());
        let value = field(&schema, 14, "value");
        assert!(value.required, "every alternative provides the field");
        assert!(!value.multiple, "single selection per parse");
        assert_eq!(value.targets, vec![term(1), term(2)]);
    }

    #[test]
    fn test_normalized_field_on_sequence_fans_out() {
        let schema = field_semantics_for_grammar(&normalized_acceptance_grammar());
        let maybe = field(&schema, 15, "maybe");
        assert!(maybe.required, "plain leading child is always present");
        assert!(!maybe.multiple);
        assert_eq!(maybe.targets, vec![term(4)]);
        let value = field(&schema, 15, "value");
        assert!(value.required, "both expanded members are mandatory");
        assert!(value.multiple, "one binding expanded to two children");
        assert_eq!(value.targets, vec![term(1), term(2)]);
    }

    #[test]
    fn test_alias_does_not_disturb_field_facts() {
        // The alias on item's word alternative must not move field targets.
        let schema = field_semantics_for_grammar(&normalized_acceptance_grammar());
        let value = field(&schema, 11, "value");
        assert_eq!(value.targets, vec![term(1), term(2)]);
        assert!(value.required);
    }

    #[test]
    fn test_helpers_have_no_public_node_entry() {
        // Every owner key in the schema must be a rule the generator would
        // consider: helpers only appear when named. Anonymous helpers are
        // facts for their referencing field, not nodes.
        let grammar = normalized_acceptance_grammar();
        let schema = field_semantics_for_grammar(&grammar);
        for owner in schema.keys() {
            let named = grammar.rule_names.contains_key(owner);
            let resolves = !matches!(aux_shape(&grammar, *owner), AuxShape::Opaque);
            assert!(
                named || !resolves,
                "anonymous helper {owner:?} must not own a schema entry"
            );
        }
    }

    #[test]
    fn repeat_slots_grant_only_unbound_items_in_both_directions() {
        for item_position in [0, 1] {
            for (base_bound, step_bound, expected) in [
                (true, true, None),
                (false, true, Some((true, false))),
                (true, false, Some((false, true))),
                (false, false, Some((true, true))),
            ] {
                let mut grammar = Grammar::new("mixed".into());
                let mut pid = 0;
                let helper = Symbol::NonTerminal(SymbolId(2));
                let word = Symbol::NonTerminal(SymbolId(3));
                grammar.rule_names.insert(SymbolId(1), "root".into());
                grammar.rule_names.insert(SymbolId(3), "word".into());
                grammar.fields.insert(FieldId(0), "item".into());
                let binding =
                    |bound: bool, slot| bound.then_some((FieldId(0), slot)).into_iter().collect();
                add_rule(&mut grammar, &mut pid, 1, vec![helper.clone()], vec![]);
                add_rule(
                    &mut grammar,
                    &mut pid,
                    2,
                    vec![word.clone()],
                    binding(base_bound, 0),
                );
                let mut step = vec![helper];
                step.insert(item_position, word.clone());
                add_rule(
                    &mut grammar,
                    &mut pid,
                    2,
                    step,
                    binding(step_bound, item_position),
                );
                let children = child_semantics_for_grammar(&grammar);
                let actual = children.get(&SymbolId(1)).map(|facts| {
                    assert_eq!(facts.targets, [word]);
                    (facts.required, facts.multiple)
                });
                assert_eq!(
                    actual, expected,
                    "item slot {item_position}, base {base_bound}, step {step_bound}"
                );
            }
        }
    }

    #[test]
    fn test_aux_shape_detects_all_helper_forms() {
        let mut grammar = Grammar::new("shapes".to_string());
        let mut pid = 0u16;
        let mut add = |grammar: &mut Grammar, lhs: u16, rhs: Vec<Symbol>| {
            grammar.add_rule(Rule {
                lhs: SymbolId(lhs),
                rhs,
                precedence: None,
                associativity: None,
                fields: vec![],
                production_id: ProductionId(pid),
            });
            pid += 1;
        };
        let t = |id: u16| Symbol::Terminal(SymbolId(id));
        let nt = |id: u16| Symbol::NonTerminal(SymbolId(id));
        // Optional: aux -> [inner] | [Epsilon] (either order).
        add(&mut grammar, 100, vec![t(1)]);
        add(&mut grammar, 100, vec![Symbol::Epsilon]);
        assert_eq!(
            aux_shape(&grammar, SymbolId(100)),
            AuxShape::Choice {
                members: vec![t(1), Symbol::Epsilon]
            }
        );
        add(&mut grammar, 101, vec![Symbol::Epsilon]);
        add(&mut grammar, 101, vec![t(2)]);
        assert_eq!(
            aux_shape(&grammar, SymbolId(101)),
            AuxShape::Choice {
                members: vec![Symbol::Epsilon, t(2)]
            }
        );
        // Repeat: aux -> [aux, inner] | [Epsilon].
        add(&mut grammar, 102, vec![nt(102), t(1)]);
        add(&mut grammar, 102, vec![Symbol::Epsilon]);
        assert_eq!(
            aux_shape(&grammar, SymbolId(102)),
            AuxShape::Repeat { inner: t(1) }
        );
        // RepeatOne: aux -> [aux, inner] | [inner].
        add(&mut grammar, 103, vec![nt(103), t(1)]);
        add(&mut grammar, 103, vec![t(1)]);
        assert_eq!(
            aux_shape(&grammar, SymbolId(103)),
            AuxShape::RepeatOne { inner: t(1) }
        );
        // Plain multi-alternative choice.
        add(&mut grammar, 104, vec![t(1)]);
        add(&mut grammar, 104, vec![t(2)]);
        assert_eq!(
            aux_shape(&grammar, SymbolId(104)),
            AuxShape::Choice {
                members: vec![t(1), t(2)]
            }
        );
        // Opaque cases: multi-symbol alternatives, self-only recursion,
        // single non-epsilon member, unknown id.
        add(&mut grammar, 105, vec![t(1), t(2)]);
        add(&mut grammar, 105, vec![Symbol::Epsilon]);
        assert_eq!(aux_shape(&grammar, SymbolId(105)), AuxShape::Opaque);
        add(&mut grammar, 106, vec![nt(106)]);
        add(&mut grammar, 106, vec![Symbol::Epsilon]);
        assert_eq!(aux_shape(&grammar, SymbolId(106)), AuxShape::Opaque);
        add(&mut grammar, 107, vec![t(1)]);
        assert_eq!(aux_shape(&grammar, SymbolId(107)), AuxShape::Opaque);
        assert_eq!(aux_shape(&grammar, SymbolId(999)), AuxShape::Opaque);
    }

    #[test]
    fn test_static_node_types_agree_on_normalized_rules() {
        let grammar = normalized_acceptance_grammar();
        let canonical = crate::NodeTypesGenerator::new(&grammar).generate().unwrap();
        let canonical: Vec<serde_json::Value> = serde_json::from_str(&canonical).unwrap();
        let generator = crate::StaticLanguageGenerator::new(
            grammar,
            crate::empty_table!(states: 1, terms: 0, nonterms: 0),
        );
        let projected: Vec<serde_json::Value> =
            serde_json::from_str(&generator.generate_node_types()).unwrap();
        for name in ["start", "item", "pair", "opts", "pick", "seqfield"] {
            let expected = canonical.iter().find(|row| row["type"] == name).unwrap();
            let actual = projected.iter().find(|row| row["type"] == name).unwrap();
            assert_eq!(actual, expected, "{name}");
        }
        assert!(
            projected
                .iter()
                .all(|n| !n["type"].as_str().unwrap().starts_with("rule_"))
        );
        // Preserve the distinct top-level token inventories.
        assert!(
            projected
                .iter()
                .any(|n| n["type"] == "num" && n["named"] == true)
        );
        assert!(!projected.iter().any(|n| n["type"] == "+"));
        assert!(
            canonical
                .iter()
                .any(|n| n["type"] == "+" && n["named"] == false)
        );
    }

    #[test]
    fn test_node_types_json_reflects_canonical_schema() {
        use crate::node_types::NodeTypesGenerator;

        let grammar = normalized_acceptance_grammar();
        let json = NodeTypesGenerator::new(&grammar)
            .generate()
            .expect("node types generate");
        let parsed: Vec<serde_json::Value> =
            serde_json::from_str(&json).expect("valid JSON output");
        let by_type: std::collections::HashMap<&str, &serde_json::Value> = parsed
            .iter()
            .map(|node| (node["type"].as_str().unwrap_or(""), node))
            .collect();

        // No anonymous helper becomes a public node type.
        for name in by_type.keys() {
            assert!(
                !name.starts_with("rule_"),
                "helper {name} must not appear as a public node type"
            );
        }

        // Repeat: optional + multiple + leaf target (was required/singular/helper).
        let items = &by_type["opts"]["fields"]["items"];
        assert_eq!(items["required"], false);
        assert_eq!(items["multiple"], true);
        assert_eq!(items["types"].as_array().unwrap().len(), 1);
        assert_eq!(items["types"][0]["type"], "word");

        // Choice: required (every alternative provides it) with both targets.
        let pick = &by_type["pick"]["fields"]["value"];
        assert_eq!(pick["required"], true);
        assert_eq!(pick["multiple"], false);
        let mut pick_types: Vec<&str> = pick["types"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["type"].as_str().unwrap())
            .collect();
        pick_types.sort();
        assert_eq!(pick_types, vec!["num", "word"]);

        // Mandatory + optional in one alternative stays required and multiple.
        let pair = &by_type["pair"]["fields"]["value"];
        assert_eq!(pair["required"], true);
        assert_eq!(pair["multiple"], true);
        assert_eq!(pair["types"].as_array().unwrap().len(), 1);
        assert_eq!(pair["types"][0]["type"], "item");

        // Field on a sequence fans out to both member targets.
        let seqfield = &by_type["seqfield"]["fields"]["value"];
        assert_eq!(seqfield["required"], true);
        assert_eq!(seqfield["multiple"], true);
        let mut seq_types: Vec<&str> = seqfield["types"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["type"].as_str().unwrap())
            .collect();
        seq_types.sort();
        assert_eq!(seq_types, vec!["num", "word"]);
    }

    #[test]
    fn test_hidden_multi_symbol_rule_expands_in_children_fields_and_subtypes() {
        use crate::node_types::NodeTypesGenerator;

        let mut grammar = Grammar::new("hidden".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            token("num", TokenPattern::Regex(r"\d+".to_string())),
        );
        grammar.tokens.insert(
            SymbolId(2),
            token("word", TokenPattern::Regex(r"[a-z]+".to_string())),
        );
        for (id, name) in [
            (20u16, "node"),
            (21, "_pair"),
            (22, "item"),
            (23, "other"),
            (24, "expr"),
            (25, "holder"),
        ] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
        }
        grammar.fields.insert(FieldId(1), "value".to_string());
        let mut pid = 0u16;
        let nt = |id: u16| Symbol::NonTerminal(SymbolId(id));
        // node -> _pair (unfielded child through hidden multi-symbol rule)
        add_rule(&mut grammar, &mut pid, 20, vec![nt(21)], vec![]);
        // _pair -> item other (multi-symbol, non-recursive: Opaque shape)
        add_rule(&mut grammar, &mut pid, 21, vec![nt(22), nt(23)], vec![]);
        assert_eq!(aux_shape(&grammar, SymbolId(21)), AuxShape::Opaque);
        add_rule(&mut grammar, &mut pid, 22, vec![term(1)], vec![]);
        add_rule(&mut grammar, &mut pid, 23, vec![term(2)], vec![]);
        // expr (supertype) -> _pair
        add_rule(&mut grammar, &mut pid, 24, vec![nt(21)], vec![]);
        grammar.supertypes.push(SymbolId(24));
        // holder -> value:_pair (field through same hidden rule)
        add_rule(
            &mut grammar,
            &mut pid,
            25,
            vec![nt(21)],
            vec![(FieldId(1), 0)],
        );

        let children = child_semantics_for_grammar(&grammar);
        let node_children = children
            .get(&SymbolId(20))
            .expect("node must have expanded children");
        assert_eq!(node_children.targets, vec![nt(22), nt(23)]);
        assert!(node_children.required);
        assert!(node_children.multiple);

        let fields = field_semantics_for_grammar(&grammar);
        let value = field(&fields, 25, "value");
        assert_eq!(value.targets, vec![nt(22), nt(23)]);
        assert!(value.multiple);

        let subtypes = subtype_semantics_for_grammar(&grammar);
        assert_eq!(
            subtypes.get(&SymbolId(24)),
            Some(&vec![nt(22), nt(23)]),
            "supertype must expand hidden rule, not reference it"
        );

        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        assert!(!json.contains("_pair"), "dangling _pair reference: {json}");
        let parsed: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
        let by_type: std::collections::HashMap<&str, &serde_json::Value> = parsed
            .iter()
            .map(|n| (n["type"].as_str().unwrap_or(""), n))
            .collect();
        assert!(!by_type.contains_key("_pair"));
        let child_types: Vec<&str> = by_type["node"]["children"]["types"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["type"].as_str().unwrap())
            .collect();
        assert_eq!(child_types, vec!["item", "other"]);
        assert_eq!(by_type["node"]["children"]["multiple"], true);
        assert_eq!(by_type["node"]["children"]["required"], true);
        let subtype_types: Vec<&str> = by_type["expr"]["subtypes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["type"].as_str().unwrap())
            .collect();
        assert_eq!(subtype_types, vec!["item", "other"]);
    }

    #[test]
    fn test_recursive_hidden_rule_expands_without_dangling_reference() {
        use crate::node_types::NodeTypesGenerator;

        let mut grammar = Grammar::new("recursive-hidden".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            token("num", TokenPattern::Regex(r"\d+".to_string())),
        );
        for (id, name) in [
            (20u16, "node"),
            (21, "_list"),
            (22, "item"),
            (24, "expr"),
            (25, "holder"),
        ] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
        }
        grammar.fields.insert(FieldId(1), "value".to_string());
        let mut pid = 0u16;
        let nt = |id: u16| Symbol::NonTerminal(SymbolId(id));
        // node -> _list (unfielded child through recursive hidden rule)
        add_rule(&mut grammar, &mut pid, 20, vec![nt(21)], vec![]);
        // expr (supertype) -> _list; holder -> value:_list
        add_rule(&mut grammar, &mut pid, 24, vec![nt(21)], vec![]);
        grammar.supertypes.push(SymbolId(24));
        add_rule(
            &mut grammar,
            &mut pid,
            25,
            vec![nt(21)],
            vec![(FieldId(1), 0)],
        );
        // _list -> item item _list | item (recursive, multi-symbol: Opaque)
        add_rule(
            &mut grammar,
            &mut pid,
            21,
            vec![nt(22), nt(22), nt(21)],
            vec![],
        );
        add_rule(&mut grammar, &mut pid, 21, vec![nt(22)], vec![]);
        assert_eq!(aux_shape(&grammar, SymbolId(21)), AuxShape::Opaque);
        add_rule(&mut grammar, &mut pid, 22, vec![term(1)], vec![]);

        let children = child_semantics_for_grammar(&grammar);
        let node_children = children
            .get(&SymbolId(20))
            .expect("node must have expanded children");
        assert_eq!(node_children.targets, vec![nt(22)]);
        assert!(node_children.multiple, "recursive list yields many items");
        assert!(node_children.required);

        let fields = field_semantics_for_grammar(&grammar);
        let value = field(&fields, 25, "value");
        assert_eq!(value.targets, vec![nt(22)]);
        assert!(value.multiple);
        let subtypes = subtype_semantics_for_grammar(&grammar);
        assert_eq!(subtypes.get(&SymbolId(24)), Some(&vec![nt(22)]));

        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        assert!(!json.contains("_list"), "dangling _list reference: {json}");
    }

    #[test]
    fn test_recursive_only_alternative_preserves_cardinality() {
        use crate::node_types::NodeTypesGenerator;

        let mut grammar = Grammar::new("recursive-only".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            token("num", TokenPattern::Regex(r"\d+".to_string())),
        );
        for (id, pat) in [(2u16, "("), (3, ")")] {
            grammar.tokens.insert(
                SymbolId(id),
                token(pat, TokenPattern::String(pat.to_string())),
            );
        }
        for (id, name) in [(20u16, "node"), (21, "_branch"), (22, "item")] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
        }
        let mut pid = 0u16;
        let nt = |id: u16| Symbol::NonTerminal(SymbolId(id));
        // node -> _branch
        add_rule(&mut grammar, &mut pid, 20, vec![nt(21)], vec![]);
        // _branch -> "(" _branch _branch ")" | item
        add_rule(
            &mut grammar,
            &mut pid,
            21,
            vec![term(2), nt(21), nt(21), term(3)],
            vec![],
        );
        add_rule(&mut grammar, &mut pid, 21, vec![nt(22)], vec![]);
        add_rule(&mut grammar, &mut pid, 22, vec![term(1)], vec![]);

        let children = child_semantics_for_grammar(&grammar);
        let node_children = children
            .get(&SymbolId(20))
            .expect("node must have expanded children");
        assert_eq!(node_children.targets, vec![nt(22)]);
        assert!(
            node_children.required,
            "every terminating parse yields a named child: {node_children:?}"
        );
        assert!(
            node_children.multiple,
            "recursive branching yields several children: {node_children:?}"
        );

        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        assert!(
            !json.contains("_branch"),
            "dangling _branch reference: {json}"
        );
    }

    #[test]
    fn test_declared_hidden_supertype_reference_is_preserved() {
        use crate::node_types::NodeTypesGenerator;

        let mut grammar = Grammar::new("supertype-ref".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            token("num", TokenPattern::Regex(r"\d+".to_string())),
        );
        for (id, name) in [(22u16, "item"), (24, "_expression"), (25, "holder")] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
        }
        grammar.fields.insert(FieldId(1), "value".to_string());
        let mut pid = 0u16;
        let nt = |id: u16| Symbol::NonTerminal(SymbolId(id));
        add_rule(&mut grammar, &mut pid, 22, vec![term(1)], vec![]);
        // Declared hidden supertype: _expression -> item
        add_rule(&mut grammar, &mut pid, 24, vec![nt(22)], vec![]);
        grammar.supertypes.push(SymbolId(24));
        // holder -> value:_expression (reference must be preserved, not expanded)
        add_rule(
            &mut grammar,
            &mut pid,
            25,
            vec![nt(24)],
            vec![(FieldId(1), 0)],
        );

        grammar.rule_names.insert(SymbolId(26), "unfielded".into());
        add_rule(&mut grammar, &mut pid, 26, vec![nt(24)], vec![]);

        let fields = field_semantics_for_grammar(&grammar);
        assert_eq!(field(&fields, 25, "value").targets, vec![nt(24)]);
        let subtypes = subtype_semantics_for_grammar(&grammar);
        assert_eq!(subtypes.get(&SymbolId(24)), Some(&vec![nt(22)]));

        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        let parsed: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
        let by_type: std::collections::HashMap<&str, &serde_json::Value> = parsed
            .iter()
            .map(|n| (n["type"].as_str().unwrap_or(""), n))
            .collect();
        assert_eq!(
            by_type["holder"]["fields"]["value"]["types"][0]["type"], "_expression",
            "field must reference the declared supertype: {json}"
        );
        assert!(by_type.contains_key("_expression"));
        assert_eq!(
            by_type["unfielded"]["children"]["types"],
            serde_json::json!([{"type": "_expression", "named": true}])
        );
        let generator = crate::StaticLanguageGenerator::new(
            grammar,
            crate::empty_table!(states: 1, terms: 0, nonterms: 0),
        );
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(&generator.generate_node_types()).unwrap();
        for name in ["holder", "unfielded", "_expression"] {
            let row = rows.iter().find(|row| row["type"] == name).unwrap();
            assert_eq!(row, by_type[name], "{name}");
        }
    }

    #[test]
    fn test_choice_supertype_always_has_a_row_for_field_and_child_references() {
        let mut grammar = Grammar::new("choice_supertype".into());
        grammar.tokens.insert(
            SymbolId(1),
            token("num", TokenPattern::Regex(r"\d+".into())),
        );
        grammar.tokens.insert(
            SymbolId(2),
            token("word", TokenPattern::Regex("[a-z]+".into())),
        );
        grammar.fields.insert(FieldId(1), "value".into());
        for (id, name) in [(10, "holder"), (11, "reader"), (42, "_expr")] {
            grammar.rule_names.insert(SymbolId(id), name.into());
        }
        let mut pid = 0;
        let expr = SymbolId(42);
        let reference = || vec![Symbol::NonTerminal(expr)];
        add_rule(
            &mut grammar,
            &mut pid,
            10,
            reference(),
            vec![(FieldId(1), 0)],
        );
        add_rule(&mut grammar, &mut pid, 11, reference(), vec![]);
        add_rule(&mut grammar, &mut pid, 42, vec![term(1)], vec![]);
        add_rule(&mut grammar, &mut pid, 42, vec![term(2)], vec![]);
        grammar.supertypes.push(expr);
        for name in ["_expr", "rule_42"] {
            if name == "rule_42" {
                grammar.rule_names.shift_remove(&expr);
            }
            grammar.validate().unwrap();
            let projected = crate::StaticLanguageGenerator::new(
                grammar.clone(),
                crate::empty_table!(states: 1, terms: 0, nonterms: 0),
            );
            for json in [
                crate::NodeTypesGenerator::new(&grammar).generate().unwrap(),
                projected.generate_node_types(),
            ] {
                let rows: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
                let get = |key: &str| rows.iter().find(|row| row["type"] == key).unwrap();
                let target = serde_json::json!([{"type": name, "named": true}]);
                assert_eq!(get("holder")["fields"]["value"]["types"], target);
                assert_eq!(get("reader")["children"]["types"], target);
                assert_eq!(
                    get(name)["subtypes"],
                    serde_json::json!([
                        {"type": "num", "named": true},
                        {"type": "word", "named": true}
                    ])
                );
            }
        }
    }

    #[test]
    fn test_hidden_rule_fielded_position_hoists_to_parent_not_children() {
        use crate::node_types::NodeTypesGenerator;

        let mut grammar = Grammar::new("hidden-field".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            token("ident", TokenPattern::Regex(r"[a-z]+".to_string())),
        );
        grammar.tokens.insert(
            SymbolId(2),
            token("num", TokenPattern::Regex(r"\d+".to_string())),
        );
        for (id, name) in [(20u16, "node"), (21, "_x"), (22, "item"), (25, "holder")] {
            grammar.rule_names.insert(SymbolId(id), name.to_string());
        }
        grammar.fields.insert(FieldId(1), "name".to_string());
        grammar.fields.insert(FieldId(2), "value".to_string());
        let mut pid = 0u16;
        let nt = |id: u16| Symbol::NonTerminal(SymbolId(id));
        // node -> _x (unfielded reach into hidden rule)
        add_rule(&mut grammar, &mut pid, 20, vec![nt(21)], vec![]);
        // _x -> name:ident item
        add_rule(
            &mut grammar,
            &mut pid,
            21,
            vec![term(1), nt(22)],
            vec![(FieldId(1), 0)],
        );
        add_rule(&mut grammar, &mut pid, 22, vec![term(2)], vec![]);
        // holder -> value:_x (fielded reach: inner field still hoists,
        // the parent field covers only the unfielded remainder)
        add_rule(
            &mut grammar,
            &mut pid,
            25,
            vec![nt(21)],
            vec![(FieldId(2), 0)],
        );

        let children = child_semantics_for_grammar(&grammar);
        let node_children = children
            .get(&SymbolId(20))
            .expect("node must have expanded children");
        assert_eq!(
            node_children.targets,
            vec![nt(22)],
            "fielded ident must not be an unfielded child"
        );
        assert!(node_children.required);
        assert!(
            !node_children.multiple,
            "one unfielded child, not two: {node_children:?}"
        );

        let fields = field_semantics_for_grammar(&grammar);
        let name = field(&fields, 20, "name");
        assert_eq!(name.targets, vec![term(1)]);
        assert!(name.required);
        assert!(!name.multiple);

        let value = field(&fields, 25, "value");
        assert_eq!(
            value.targets,
            vec![nt(22)],
            "parent field must not claim the hoisted fielded position"
        );
        let holder_name = field(&fields, 25, "name");
        assert_eq!(holder_name.targets, vec![term(1)]);

        let json = NodeTypesGenerator::new(&grammar).generate().unwrap();
        assert!(!json.contains("_x"), "dangling _x reference: {json}");
        let parsed: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
        let by_type: std::collections::HashMap<&str, &serde_json::Value> = parsed
            .iter()
            .map(|n| (n["type"].as_str().unwrap_or(""), n))
            .collect();
        let child_types: Vec<&str> = by_type["node"]["children"]["types"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["type"].as_str().unwrap())
            .collect();
        assert_eq!(child_types, vec!["item"]);
        assert_eq!(by_type["node"]["children"]["multiple"], false);
        assert_eq!(
            by_type["node"]["fields"]["name"]["types"][0]["type"],
            "ident"
        );
        assert_eq!(by_type["node"]["fields"]["name"]["required"], true);
    }

    #[test]
    fn test_deeply_nested_hidden_expansion_completes() {
        // _g{k} -> _g{k-1} _g{k-1} | item, _g0 -> item, node -> _g25.
        // Without memoized resolution this visits the base helper 2^25
        // times; with caching it is linear in the number of helpers.
        let mut grammar = Grammar::new("nested-hidden".to_string());
        grammar.tokens.insert(
            SymbolId(1),
            token("num", TokenPattern::Regex(r"\d+".to_string())),
        );
        grammar.rule_names.insert(SymbolId(22), "item".to_string());
        grammar.rule_names.insert(SymbolId(20), "node".to_string());
        let mut pid = 0u16;
        let nt = |id: u16| Symbol::NonTerminal(SymbolId(id));
        add_rule(&mut grammar, &mut pid, 22, vec![term(1)], vec![]);
        // Helper ids 100..=125 (_g0..=_g25).
        for k in 0..=25u16 {
            let id = 100 + k;
            grammar.rule_names.insert(SymbolId(id), format!("_g{k}"));
            if k == 0 {
                add_rule(&mut grammar, &mut pid, id, vec![nt(22)], vec![]);
            } else {
                add_rule(
                    &mut grammar,
                    &mut pid,
                    id,
                    vec![nt(id - 1), nt(id - 1)],
                    vec![],
                );
                add_rule(&mut grammar, &mut pid, id, vec![nt(22)], vec![]);
            }
        }
        add_rule(&mut grammar, &mut pid, 20, vec![nt(125)], vec![]);
        let children = child_semantics_for_grammar(&grammar);
        let node_children = children
            .get(&SymbolId(20))
            .expect("node must have expanded children");
        assert_eq!(node_children.targets, vec![nt(22)]);
        assert!(node_children.multiple);
    }
}
