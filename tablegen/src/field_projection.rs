//! Canonical first-slice selected-node projection programs.
//!
//! Only allocation-time optional origins and producer-declared hidden wrappers
//! grant transparent carrier traversal. Unsupported alternatives and composite
//! origins are omitted, never guessed.
//! In particular, producer-recorded nested composite repeat items
//! (`Choice`/`Optional`/`Repeat`/`RepeatOne` inside `Repeat` or `RepeatOne`,
//! see `adze_ir::RepeatFieldOrigin::is_nested_composite`) are not admitted by
//! revision 4 here, nor by the stacked revision-3 repeat carrier (PR #1300
//! design, leaf items only). This program omits their owners.
//! [`crate::field_projection::unadmitted_nested_repeat_owners`]
//! identifies them so the CompleteIR runtime can report
//! `FieldProjectionError::Incomplete` instead of returning an empty field.
//!
//! Leaf `RepeatOne` (`OneOrMore`) origins are admitted by revision 3 on the
//! same terms as leaf `Repeat` origins. Their non-recursive alternative is a
//! single item rather than an empty occurrence, so one target is the minimum;
//! zero targets remain impossible and are refused by the required fact.
//!
//! Left-recursion-transformed carriers share revision 3. `GrammarOptimizer`
//! rewrites `H -> H item | base` into an entry plus a self-recursive loop and
//! retargets the retained origin, so the owner slot names the entry helper
//! while the carried ordinals index the loop helper's rule list. Both
//! identities are producer-recorded; a slot naming neither is refused.
//!
//! Revision 4 adds an alternative dimension. An owner with several prepared
//! alternatives carries one program per alternative, so a same-named field
//! whose target kind differs per alternative (an enum with a field on more than
//! one variant) is validated alternative by alternative instead of being
//! refused wholesale. A field slot may also name one hidden single-alternative
//! helper whose all-leaf rule carries the declared target; that transition is
//! explicit ([`crate::field_projection::TransparentCarrier`])
//! and never guessed from a helper's shape.
use adze_ir::{Grammar, RepeatFieldOrigin, RepeatKind, Symbol, SymbolId};

/// Shared projection interpretation revision. Revision 2 certifies direct FIELD
/// observations for admitted single-rule owners with no optional transitions.
/// Revision 3 adds retained repeat carriers: a field occurrence may expand to
/// zero, one, or several target occurrences in source order. An empty repeat
/// yields zero occurrences; it never yields an Empty/None occurrence.
/// `OneOrMore` (`RepeatOne`) carriers share revision 3: their base
/// alternative is a single item, so they expand to one or several targets and
/// zero remains impossible. Revision 4 adds per-alternative owner programs and
/// explicit hidden-helper transitions.
pub const FIELD_PROJECTION_REVISION: u32 = 4;

/// Generated programs containing annotated vector element transitions.
/// Older projections remain at their original revision.
pub const VECTOR_PROJECTION_REVISION: u32 = 5;

/// One original field occurrence in an unambiguous prepared owner alternative.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldOccurrence {
    /// Canonical field name.
    pub name: String,
    /// Physical RHS slot in the owning alternative (excluding non-RHS extras).
    pub position: usize,
    /// Original grammar identity of the actual selected target.
    pub target: SymbolId,
    /// Explicit optional carrier, if this occurrence may be absent.
    pub optional: Option<OptionalCarrier>,
    /// Explicit repeat carrier, if this occurrence expands to several targets.
    pub repeat: Option<RepeatCarrier>,
    /// Explicit hidden-helper transition, if the slot holds a helper whose
    /// only alternative carries the declared target.
    pub transparent: Option<TransparentCarrier>,
}
/// Explicit producer-sanctioned retained or unary-elided optional carrier.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionalCarrier {
    /// Allocated carrier identity.
    pub helper: SymbolId,
    /// Present syntax alternative in the carrier's rule list.
    pub present_alternative: usize,
    /// Empty syntax alternative in that same list.
    pub empty_alternative: usize,
}
/// Explicit producer-sanctioned recursive repeat carrier.
/// Initially the loop recurs as `helper item`. A `OneOrMore` repeat has
/// a mandatory item in the base. After left-recursion elimination the loop
/// recurs as `item helper`, its base is empty and the mandatory first item
/// moves to the entry rule. Selected items remain in source order.
#[derive(Clone, Debug, PartialEq)]
pub struct RepeatCarrier {
    /// Allocated carrier identity.
    pub helper: SymbolId,
    /// Recursive syntax alternative in the carrier's rule list.
    pub recursive_alternative: usize,
    /// Base alternative in that same list. It contains one item only on
    /// an untransformed `OneOrMore` loop.
    pub empty_alternative: usize,
}
/// Explicit producer-sanctioned pass-through through one hidden helper rule.
///
/// The owner slot holds `helper`, a hidden rule with one all-leaf alternative.
/// A field on the owner can pass through an unfielded helper. Fields declared
/// on a hidden variant instead keep their individual inner binding positions.
#[derive(Clone, Debug, PartialEq)]
pub struct TransparentCarrier {
    /// Hidden helper symbol occupying the field's prepared slot.
    pub helper: SymbolId,
    /// Slot inside that helper's single alternative holding the target.
    pub position: usize,
}
/// One prepared alternative of one admitted owner.
///
/// Alternatives are identity-bearing, not ordinal-only: a consumer selects the
/// single alternative whose prepared RHS matches the selected children, so a
/// stale or reordered alternative list cannot silently project another
/// alternative's targets.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerAlternative {
    /// Prepared RHS identities, before native unary carrier elision.
    pub rhs: Vec<SymbolId>,
    /// Ordered source field occurrences.
    pub fields: Vec<FieldOccurrence>,
}
/// One admitted owner with at least one fully encoded alternative.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerProjection {
    /// Original grammar owner identity.
    pub owner: SymbolId,
    /// Every prepared alternative, in producer order.
    pub alternatives: Vec<OwnerAlternative>,
}
fn leaf(symbol: &Symbol) -> Option<SymbolId> {
    match symbol {
        Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => Some(*id),
        _ => None,
    }
}
/// Owners whose fielded repeat item is a nested composite, classified for
/// fail-closed denial only.
///
/// This shape check grants nothing: it only names owners that the runtime
/// must report as explicit `Incomplete` instead of facts-only
/// `Unavailable`. Detection uses the normalized carrier shape — a field
/// slot holding a repeat helper (`helper -> helper item | epsilon`, or a
/// wider recursive alternative for sequence items) whose item is itself a
/// helper with a recognized composite shape (`Choice`, `Optional` via its
/// choice-with-epsilon form, `Repeat`, or `RepeatOne`). Hand-written rules
/// with the same shape are also denied, which is safe: denial never
/// invents a target. Leaf repeat items are not included: a named
/// nonterminal item is a user leaf even if its alternatives are
/// choice-shaped, and owners are checked across every alternative.
///
/// The field slot may name a left-recursion entry helper rather than the loop
/// helper itself. The classifier follows only the explicit
/// single-symbol entry wrapper or the optimizer's verbatim copy of the loop
/// alternatives, so a transformed nested-composite owner keeps the same
/// explicit `Incomplete` classification as its untransformed form.
#[must_use]
pub fn unadmitted_nested_repeat_owners(grammar: &Grammar) -> Vec<SymbolId> {
    let mut denied = Vec::new();
    for (owner, rules) in &grammar.rules {
        // A nested repeat in any alternative denies the entire owner. This
        // preserves explicit Incomplete on multi-alternative owners too.
        let is_denied = rules.iter().any(|rule| {
            rule.fields.iter().any(|(field, position)| {
                if !grammar.fields.contains_key(field) {
                    return false;
                }
                let Some(Symbol::NonTerminal(slot)) = rule.rhs.get(*position) else {
                    return false;
                };
                // Left-recursion elimination replaces the observed carrier
                // with an entry wrapper `slot -> loop`; the repeat itself is
                // the loop. Denial must follow that producer/optimizer
                // relation, otherwise the owner downgrades from explicit
                // `Incomplete` to facts-only `Unavailable`.
                let carrier_head = repeat_carrier_head(grammar, *slot);
                let Some(carrier) = grammar.rules.get(&carrier_head) else {
                    return false;
                };
                // Carrier must be a repeat: one zero-occurrence base plus at
                // least one self-recursive alternative. A wider recursive
                // alternative is a sequence item, itself composite.
                // (`OneOrMore`/`RepeatOne` nested items keep the historical
                // facts-only split; only the zero-occurrence carrier shape is
                // classified here.)
                let has_empty = carrier
                    .iter()
                    .any(|alt| alt.rhs.is_empty() || alt.rhs == [Symbol::Epsilon]);
                if !has_empty {
                    return false;
                }
                carrier.iter().any(|alt| match alt.rhs.as_slice() {
                    [Symbol::NonTerminal(head), item] if *head == carrier_head => {
                        denies_item(grammar, carrier_head, item)
                    }
                    // The optimized loop alternates item-first:
                    // `loop -> item loop` (or a wider sequence item).
                    [item, Symbol::NonTerminal(tail)] if *tail == carrier_head => {
                        denies_item(grammar, carrier_head, item)
                    }
                    [Symbol::NonTerminal(head), ..] if *head == carrier_head => true,
                    [.., Symbol::NonTerminal(tail)] if *tail == carrier_head => true,
                    _ => false,
                })
            })
        });
        if is_denied {
            denied.push(*owner);
        }
    }
    denied
}

/// Whether one alternative names the given symbol anywhere in its RHS.
fn mentions(rule: &adze_ir::Rule, symbol: SymbolId) -> bool {
    rule.rhs
        .iter()
        .any(|item| matches!(item, Symbol::NonTerminal(id) if *id == symbol))
}

/// Follow a producer/optimizer-created entry wrapper to the self-recursive
/// loop helper.
///
/// Left-recursion elimination rewrites `H -> H item | base` into an entry plus
/// a loop `H' -> item H' | base`. Until the unit wrapper is inlined the entry is
/// the single-symbol rule `H -> H'`; afterwards the optimizer copies the loop
/// alternatives under the entry. Only those two explicit, unambiguous shapes are
/// followed; any other shape keeps its own identity.
fn repeat_carrier_head(grammar: &Grammar, helper: SymbolId) -> SymbolId {
    let Some(rules) = grammar.rules.get(&helper) else {
        return helper;
    };
    if let [rule] = rules.as_slice()
        && rule.fields.is_empty()
        && let [Symbol::NonTerminal(loop_id)] = rule.rhs.as_slice()
        && *loop_id != helper
        && grammar
            .rules
            .get(loop_id)
            .is_some_and(|rules| rules.iter().any(|alt| mentions(alt, *loop_id)))
    {
        return *loop_id;
    }
    // Copied entry: every alternative of the entry also exists verbatim under
    // one unique trailing helper, and that helper is self-recursive.
    let mut tails = rules.iter().filter_map(|alt| match alt.rhs.last() {
        Some(Symbol::NonTerminal(tail)) if *tail != helper => Some(*tail),
        _ => None,
    });
    let Some(tail) = tails.next() else {
        return helper;
    };
    if tails.any(|other| other != tail) {
        return helper;
    }
    let Some(tail_rules) = grammar.rules.get(&tail) else {
        return helper;
    };
    if tail_rules.len() == rules.len()
        && tail_rules
            .iter()
            .zip(rules)
            .all(|(tail, entry)| tail.rhs == entry.rhs)
        && tail_rules.iter().any(|alt| mentions(alt, tail))
    {
        return tail;
    }
    helper
}

/// A split `RepeatOne` entry always carries the first item. A zero-or-more
/// entry is a unit wrapper or the optimizer's copy of the loop alternatives.
fn entry_reaches_loop(grammar: &Grammar, origin: &RepeatFieldOrigin) -> bool {
    let entry = origin.entry_helper();
    let helper = origin.helper();
    if entry == helper {
        return true;
    }
    let Some(rules) = grammar.rules.get(&entry) else {
        return false;
    };
    let tail = Symbol::NonTerminal(helper);
    match (origin.kind(), rules.as_slice()) {
        (RepeatKind::OneOrMore, [rule]) => rule.rhs == [origin.item().clone(), tail],
        (RepeatKind::ZeroOrMore, [rule]) => rule.rhs == [tail],
        (RepeatKind::ZeroOrMore, [_, _]) => grammar.rules.get(&helper).is_some_and(|loop_rules| {
            rules
                .iter()
                .map(|rule| &rule.rhs)
                .eq(loop_rules.iter().map(|rule| &rule.rhs))
        }),
        _ => false,
    }
}

/// Classify one candidate repeat item: a nested composite helper denies.
fn denies_item(grammar: &Grammar, helper: SymbolId, item: &Symbol) -> bool {
    use crate::field_schema::{AuxShape, aux_shape};
    match item {
        // A leaf item is an ordinary (rev3-candidate) repeat.
        Symbol::Terminal(_) | Symbol::External(_) => false,
        Symbol::NonTerminal(inner) => {
            // A named nonterminal is a user leaf item (`Repeat(NonTerminal)`),
            // even when its own alternatives are choice-shaped; only an
            // unnamed generated aux helper denotes a nested composite item.
            // Unnamed ambiguous shapes stay fail-closed (denial only).
            *inner != helper
                && !grammar.rule_names.contains_key(inner)
                && !matches!(aux_shape(grammar, *inner), AuxShape::Opaque)
        }
        _ => true,
    }
}
/// Whether a prepared helper is an explicitly hidden wrapper rule.
///
/// Only a producer-declared hidden name (`_`-prefixed) counts. An unnamed
/// generated aux keeps the historical refusal: admitting it would be a
/// shape-only guess about a rule the producer never marked transparent.
fn hidden_wrapper(grammar: &Grammar, symbol: SymbolId) -> bool {
    grammar
        .rule_names
        .get(&symbol)
        .is_some_and(|name| name.starts_with('_'))
        && !grammar.optional_origins.contains_key(&symbol)
        && !grammar
            .repeat_field_origins
            .iter()
            .any(|origin| origin.helper() == symbol || origin.entry_helper() == symbol)
}

/// Resolve a field slot holding one hidden all-leaf wrapper down to the single
/// leaf the canonical fact names.
///
/// The helper must have exactly one prepared alternative, that alternative must
/// be all leaves, and it must not bind fields of its own; two matching leaves
/// are ambiguous and refused.
fn transparent_slot(
    grammar: &Grammar,
    fact: &crate::field_schema::FieldSemantics,
    helper: SymbolId,
) -> Option<(SymbolId, usize)> {
    if !hidden_wrapper(grammar, helper) {
        return None;
    }
    let rules = grammar.rules.get(&helper)?;
    let [rule] = rules.as_slice() else {
        return None;
    };
    if rule.rhs.is_empty() || !rule.fields.is_empty() {
        return None;
    }
    let mut resolved = None;
    for (position, symbol) in rule.rhs.iter().enumerate() {
        let id = leaf(symbol)?;
        if fact.targets.iter().any(|target| leaf(target) == Some(id)) {
            if resolved.is_some() {
                return None;
            }
            resolved = Some((id, position));
        }
    }
    resolved
}

/// Hoist the bindings of one hidden single-alternative helper occupying the
/// owner's only slot.
///
/// This is the enum-variant shape: the owner alternative is `Owner -> _Variant`
/// and the declared field lives on the hidden variant's own all-leaf rule, so
/// the owner binds nothing directly. Every hoisted occurrence keeps the
/// explicit helper transition, and a helper that is not a pure wrapper (several
/// alternatives, a non-leaf RHS, a nested carrier, or a binding the canonical
/// fact does not name) is refused rather than partially admitted.
fn hoisted_fields(
    grammar: &Grammar,
    facts: &std::collections::BTreeMap<String, crate::field_schema::FieldSemantics>,
    helper: SymbolId,
) -> Option<Vec<FieldOccurrence>> {
    if !hidden_wrapper(grammar, helper) {
        return None;
    }
    let rules = grammar.rules.get(&helper)?;
    let [rule] = rules.as_slice() else {
        return None;
    };
    if rule.rhs.is_empty() || rule.rhs.iter().any(|symbol| leaf(symbol).is_none()) {
        return None;
    }
    if rule.fields.is_empty() {
        return None;
    }
    let mut fields = Vec::with_capacity(rule.fields.len());
    let mut occurrences = std::collections::BTreeSet::new();
    for (field, position) in &rule.fields {
        // A FIELD edge has one name even when another slot shares its kind.
        if !occurrences.insert(*position) {
            return None;
        }
        let name = grammar.fields.get(field)?;
        let target = leaf(rule.rhs.get(*position)?)?;
        let fact = facts.get(name)?;
        if !fact
            .targets
            .iter()
            .any(|symbol| leaf(symbol) == Some(target))
        {
            return None;
        }
        fields.push(FieldOccurrence {
            name: name.clone(),
            position: 0,
            target,
            optional: None,
            repeat: None,
            transparent: Some(TransparentCarrier {
                helper,
                position: *position,
            }),
        });
    }
    // Every hoisted binding has the same outer position. The helper's RHS,
    // not the order in which its bindings were registered, orders the targets.
    fields.sort_by_key(|field| field.transparent.as_ref().map(|inner| inner.position));
    Some(fields)
}

/// A repeat's mandatory first item moves from the loop base to the
/// validated entry when the optimizer eliminates left recursion.
fn occurrence_is_required(
    grammar: &Grammar,
    alternative: &OwnerAlternative,
    field: &FieldOccurrence,
) -> bool {
    if field.optional.is_some() {
        return false;
    }
    let Some(repeat) = &field.repeat else {
        return true;
    };
    let Some(entry) = alternative.rhs.get(field.position) else {
        return false;
    };
    let Some(rules) = grammar.rules.get(entry) else {
        return false;
    };
    if *entry != repeat.helper {
        return matches!(rules.as_slice(), [rule] if rule.rhs.len() == 2);
    }
    rules
        .get(repeat.empty_alternative)
        .is_some_and(|rule| matches!(rule.rhs.as_slice(), [item] if *item != Symbol::Epsilon))
}

/// Cross-check a multi-alternative program against the canonical owner facts.
///
/// The facts are the shared authority the runtime validates each selected node
/// against, so an owner program that would under- or over-promise (a missing
/// alternative, an unencoded field, a wrong per-alternative target) is refused
/// instead of being admitted partially.
fn program_matches_facts(
    grammar: &Grammar,
    alternatives: &[OwnerAlternative],
    facts: Option<&std::collections::BTreeMap<String, crate::field_schema::FieldSemantics>>,
) -> bool {
    let Some(facts) = facts else {
        return alternatives
            .iter()
            .all(|alternative| alternative.fields.is_empty());
    };
    let names: std::collections::BTreeSet<&str> = alternatives
        .iter()
        .flat_map(|alternative| alternative.fields.iter().map(|field| field.name.as_str()))
        .collect();
    if names.iter().any(|name| !facts.contains_key(*name))
        || facts.keys().any(|name| !names.contains(name.as_str()))
    {
        return false;
    }
    for (name, fact) in facts {
        let per_alternative: Vec<Vec<&FieldOccurrence>> = alternatives
            .iter()
            .map(|alternative| {
                alternative
                    .fields
                    .iter()
                    .filter(|field| field.name == *name)
                    .collect()
            })
            .collect();
        // A field is required exactly when every alternative provides a
        // mandatory occurrence; an alternative that omits it makes it optional
        // for the whole owner, matching `combine_across_alternatives`.
        let required = alternatives
            .iter()
            .zip(&per_alternative)
            .all(|(alternative, fields)| {
                fields
                    .iter()
                    .any(|field| occurrence_is_required(grammar, alternative, field))
            });
        if required != fact.required {
            return false;
        }
        let multiple = per_alternative
            .iter()
            .any(|fields| fields.len() > 1 || fields.iter().any(|field| field.repeat.is_some()));
        if multiple != fact.multiple {
            return false;
        }
        let targets: std::collections::BTreeSet<SymbolId> = per_alternative
            .iter()
            .flatten()
            .map(|field| field.target)
            .collect();
        let declared: std::collections::BTreeSet<SymbolId> =
            fact.targets.iter().filter_map(leaf).collect();
        if targets != declared {
            return false;
        }
    }
    true
}

/// Build the program for one prepared owner alternative.
///
/// Every binding must resolve through a producer record or the canonical facts;
/// anything else refuses the whole owner so a consumer never receives a partial
/// alternative.
fn alternative_program(
    grammar: &Grammar,
    facts: Option<&std::collections::BTreeMap<String, crate::field_schema::FieldSemantics>>,
    owner: SymbolId,
    alternative: usize,
    rule: &adze_ir::Rule,
    hoists: &std::collections::BTreeSet<(SymbolId, usize)>,
) -> Option<OwnerAlternative> {
    // A lone epsilon is the empty alternative: it has no slots. Epsilon beside
    // other symbols stays refused, because it would shift their positions.
    let slots: &[Symbol] = match rule.rhs.as_slice() {
        [Symbol::Epsilon] => &[],
        slots => slots,
    };
    let rhs = slots.iter().map(leaf).collect::<Option<Vec<_>>>()?;
    let mut bindings = rule.fields.clone();
    for origin in &grammar.optional_field_origins {
        if origin.source_rule.owner == owner && origin.source_rule.alternative == alternative {
            let binding = (origin.field, origin.lowered_rhs_position);
            // A stale record is a denial, even when the field is also in
            // rule.fields and another alternative happens to use the helper.
            if rule.rhs.get(binding.1) != Some(&Symbol::NonTerminal(origin.helper))
                || !grammar.optional_origins.contains_key(&origin.helper)
            {
                return None;
            }
            if !bindings.contains(&binding) {
                bindings.push(binding);
            }
        }
    }
    for origin in &grammar.repeat_field_origins {
        if origin.source_rule().owner == owner && origin.source_rule().alternative == alternative {
            let binding = (origin.field(), origin.lowered_rhs_position());
            // The owner names the producer-declared entry helper. After
            // left-recursion elimination that entry wraps the loop helper
            // carrying the recursive alternatives, so the slot identity is
            // the entry, not `origin.helper()`.
            if rule.rhs.get(binding.1) != Some(&Symbol::NonTerminal(origin.entry_helper())) {
                return None;
            }
            if !bindings.contains(&binding) {
                bindings.push(binding);
            }
        }
    }
    bindings.sort_by_key(|(_, position)| *position);
    let mut fields = Vec::new();
    let mut occurrences = std::collections::BTreeSet::new();
    for (field, position) in bindings {
        if !occurrences.insert(position) {
            return None;
        }
        let name = grammar.fields.get(&field)?;
        let fact = facts?.get(name)?;
        let symbol = rule.rhs.get(position)?;
        let id = leaf(symbol)?;
        // A retained repeat site at this exact binding expands through
        // its recursive carrier; the helper shape alone grants nothing.
        let repeat_origin = grammar.repeat_field_origins.iter().find(|origin| {
            origin.source_rule().owner == owner
                && origin.source_rule().alternative == alternative
                && origin.field() == field
                && origin.lowered_rhs_position() == position
                && origin.entry_helper() == id
        });
        let (target, optional, repeat, transparent) = if let Some(origin) = repeat_origin {
            let target = leaf(origin.item())?;
            // Recursive/base alternatives are ordinals in the loop helper's
            // rule list. Before left-recursion elimination the entry and the
            // loop are the same helper; afterwards the owner slot names the
            // entry and the loop is `origin.helper()`.
            let carrier_id = origin.helper();
            let transformed = origin.entry_helper() != carrier_id;
            let carrier_rules = grammar.rules.get(&carrier_id)?;
            let recursive_ok = carrier_rules
                .get(origin.recursive_alternative())
                .is_some_and(|rule| {
                    if transformed {
                        rule.rhs == [origin.item().clone(), Symbol::NonTerminal(carrier_id)]
                    } else {
                        rule.rhs == [Symbol::NonTerminal(carrier_id), origin.item().clone()]
                    }
                });
            // `ZeroOrMore` empties to no occurrence; `OneOrMore` bases
            // to exactly one item, so zero targets stay impossible. After
            // left-recursion elimination the entry carries the mandatory
            // item and the loop's base is the empty alternative.
            let empty_ok = carrier_rules
                .get(origin.empty_alternative())
                .is_some_and(|rule| {
                    if !transformed && origin.kind() == RepeatKind::OneOrMore {
                        rule.rhs == [origin.item().clone()]
                    } else {
                        rule.rhs.is_empty() || rule.rhs == [Symbol::Epsilon]
                    }
                });
            if carrier_rules.len() != 2
                || !recursive_ok
                || !empty_ok
                || !entry_reaches_loop(grammar, origin)
                || origin.recursive_alternative() == origin.empty_alternative()
                || target == carrier_id
            {
                return None;
            }
            (
                target,
                None,
                Some(RepeatCarrier {
                    helper: carrier_id,
                    recursive_alternative: origin.recursive_alternative(),
                    empty_alternative: origin.empty_alternative(),
                }),
                None,
            )
        } else if let Some(origin) = grammar.optional_origins.get(&id) {
            let target = leaf(&origin.present)?;
            if grammar.optional_origins.contains_key(&target) {
                return None;
            }
            let carrier_rules = grammar.rules.get(&id)?;
            let present_ok = carrier_rules
                .get(origin.present_alternative)
                .is_some_and(|rule| rule.rhs == [origin.present.clone()]);
            let empty_ok = carrier_rules
                .get(origin.empty_alternative)
                .is_some_and(|rule| rule.rhs.is_empty() || rule.rhs == [Symbol::Epsilon]);
            if !present_ok || !empty_ok || origin.present_alternative == origin.empty_alternative {
                return None;
            }
            (
                target,
                Some(OptionalCarrier {
                    helper: id,
                    present_alternative: origin.present_alternative,
                    empty_alternative: origin.empty_alternative,
                }),
                None,
                None,
            )
        } else if fact.targets.iter().any(|target| leaf(target) == Some(id)) {
            (id, None, None, None)
        } else if let Some((target, inner)) = transparent_slot(grammar, fact, id) {
            (
                target,
                None,
                None,
                Some(TransparentCarrier {
                    helper: id,
                    position: inner,
                }),
            )
        } else {
            return None;
        };
        // A legacy helper resolved by the fact analyzer is not a direct
        // target and has no producer-proven carrier transition.
        if !fact
            .targets
            .iter()
            .any(|symbol| leaf(symbol) == Some(target))
            || (repeat.is_some() && !fact.multiple)
        {
            return None;
        }
        fields.push(FieldOccurrence {
            name: name.clone(),
            position,
            target,
            optional,
            repeat,
            transparent,
        });
    }
    // Revision 4 can traverse exactly one hidden helper. A field
    // contributed through a deeper chain is still present in this
    // alternative, even when another alternative makes it optional.
    let mut pending_hoist = hoists.contains(&(owner, alternative));
    for symbol in &rule.rhs {
        if let Symbol::NonTerminal(helper) = symbol
            && hidden_wrapper(grammar, *helper)
            && !grammar.supertypes.contains(helper)
            && grammar
                .rules
                .get(helper)
                .is_some_and(|rules| rules.iter().any(|rule| !rule.fields.is_empty()))
        {
            if !fields.is_empty() || rule.rhs.len() != 1 || hoists.contains(&(*helper, 0)) {
                return None;
            }
            fields = hoisted_fields(grammar, facts?, *helper)?;
            pending_hoist = false;
        }
    }
    if pending_hoist {
        return None;
    }
    Some(OwnerAlternative { rhs, fields })
}

/// Derive the shared program from retained producer provenance.
///
/// A missing owner is explicitly unsupported by this first slice. In particular,
/// legacy shape/name classification grants facts but never projection capability.
/// An owner is admitted only when every one of its prepared alternatives is fully
/// encoded; the alternative dimension never admits the rest of a partially
/// encodable owner.
#[must_use]
pub fn for_grammar(grammar: &Grammar) -> Vec<OwnerProjection> {
    let mut hoists = std::collections::BTreeSet::new();
    let schema = crate::field_schema::field_semantics_with_hoists(grammar, |owner, alternative| {
        hoists.insert((owner, alternative));
    });
    // Fail-closed: nested-composite repeat owners are never admitted,
    // even where the fact analyzer would resolve their field to the
    // repeat helper itself (sequence items). See the classifier docs.
    let denied = unadmitted_nested_repeat_owners(grammar);
    let mut owners = Vec::new();
    'owners: for (owner, rules) in &grammar.rules {
        if rules.is_empty()
            || grammar.optional_origins.contains_key(owner)
            || denied.contains(owner)
        {
            continue;
        }
        // Producer origins index the owner's prepared alternatives. An origin
        // naming an alternative this owner does not have is stale provenance;
        // admitting the other alternatives would silently drop the recorded
        // transition, so the owner is refused instead.
        let stale = grammar.optional_field_origins.iter().any(|origin| {
            origin.source_rule.owner == *owner && origin.source_rule.alternative >= rules.len()
        }) || grammar.repeat_field_origins.iter().any(|origin| {
            origin.source_rule().owner == *owner && origin.source_rule().alternative >= rules.len()
        });
        if stale {
            continue;
        }
        let facts = schema.get(owner);
        let mut alternatives = Vec::with_capacity(rules.len());
        for (alternative, rule) in rules.iter().enumerate() {
            let Some(program) =
                alternative_program(grammar, facts, *owner, alternative, rule, &hoists)
            else {
                continue 'owners;
            };
            alternatives.push(program);
        }
        // A multi-alternative program must agree with the shared facts before a
        // consumer may validate selected nodes against it.
        if alternatives.len() > 1 && !program_matches_facts(grammar, &alternatives, facts) {
            continue;
        }
        owners.push(OwnerProjection {
            owner: *owner,
            alternatives,
        });
    }
    // A transparent transition also needs the helper's own program.
    // Only one hop is encoded, so an independently refused helper or one
    // with another carrier cannot satisfy that dependency.
    let direct_helpers: std::collections::BTreeSet<_> = owners
        .iter()
        .filter_map(|owner| {
            let [alternative] = owner.alternatives.as_slice() else {
                return None;
            };
            alternative
                .fields
                .iter()
                .all(|field| {
                    field.optional.is_none()
                        && field.repeat.is_none()
                        && field.transparent.is_none()
                })
                .then_some(owner.owner)
        })
        .collect();
    owners.retain(|owner| {
        owner
            .alternatives
            .iter()
            .flat_map(|alternative| &alternative.fields)
            .all(|field| {
                field
                    .transparent
                    .as_ref()
                    .is_none_or(|transition| direct_helpers.contains(&transition.helper))
            })
    });
    let helpers = unfielded_optional_helpers(grammar, &owners);
    owners.extend(helpers);
    owners
}

/// Programs of the optional helpers that stand in an unfielded slot.
///
/// A field records its own optional helper. A slot without a field has no such
/// record, yet a native tree can hold the present symbol there instead of the
/// helper. The helper's two rules tell the runtime which symbol that is.
fn unfielded_optional_helpers(
    grammar: &Grammar,
    owners: &[OwnerProjection],
) -> Vec<OwnerProjection> {
    let slots: std::collections::BTreeSet<_> = owners
        .iter()
        .flat_map(|owner| &owner.alternatives)
        .flat_map(|rule| {
            rule.rhs
                .iter()
                .enumerate()
                .filter(|(position, _)| rule.fields.iter().all(|field| field.position != *position))
        })
        .map(|(_, symbol)| *symbol)
        .collect();
    slots
        .into_iter()
        .filter_map(|helper| {
            let origin = grammar.optional_origins.get(&helper)?;
            let present = leaf(&origin.present)?;
            let rules = grammar.rules.get(&helper)?;
            let declared = |index: usize, rhs: &[Symbol]| {
                rules
                    .get(index)
                    .is_some_and(|rule| rule.fields.is_empty() && rule.rhs == rhs)
            };
            let empty = declared(origin.empty_alternative, &[])
                || declared(origin.empty_alternative, &[Symbol::Epsilon]);
            if rules.len() != 2
                || !empty
                || !declared(
                    origin.present_alternative,
                    std::slice::from_ref(&origin.present),
                )
            {
                return None;
            }
            let mut alternatives = vec![
                OwnerAlternative {
                    rhs: Vec::new(),
                    fields: Vec::new(),
                };
                2
            ];
            alternatives
                .get_mut(origin.present_alternative)?
                .rhs
                .push(present);
            Some(OwnerProjection {
                owner: helper,
                alternatives,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::{FieldId, ProductionId, Rule};
    fn fixture() -> Grammar {
        let mut grammar = Grammar::new("optional_projection".into());
        grammar.fields.insert(FieldId(0), "value".into());
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(1))))],
            fields: vec![(FieldId(0), 0)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        });
        grammar.normalize();
        grammar
    }
    #[test]
    fn test_projection_uses_explicit_origin_independent_of_helper_name() {
        let mut grammar = fixture();
        let helper = *grammar.optional_origins.keys().next().unwrap();
        grammar
            .rule_names
            .insert(helper, "Not_A_Helper_Name".into());
        let plan = for_grammar(&grammar);
        let owner = plan
            .iter()
            .find(|owner| owner.owner == SymbolId(10))
            .unwrap();
        let owner = &owner.alternatives[0];
        assert_eq!(owner.fields[0].target, SymbolId(1));
        assert_eq!(owner.fields[0].optional.as_ref().unwrap().helper, helper);
        grammar.optional_origins.clear();
        grammar.rule_names.shift_remove(&helper);
        assert!(
            !for_grammar(&grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(10)),
            "no name/shape discovery may grant a carrier transition"
        );
    }
    #[test]
    fn test_projection_admits_a_lone_epsilon_as_the_empty_alternative() {
        let grammar = |empty: Vec<Symbol>| {
            let mut grammar = Grammar::new("empty_alternative".into());
            // Without a name, this shape is an optional helper.
            grammar.rule_names.insert(SymbolId(10), "head".into());
            grammar.fields.insert(FieldId(0), "value".into());
            for (production, rhs, fields) in [
                (0, empty, vec![]),
                (
                    1,
                    vec![Symbol::Terminal(SymbolId(1))],
                    vec![(FieldId(0), 0)],
                ),
            ] {
                grammar.add_rule(Rule {
                    lhs: SymbolId(10),
                    rhs,
                    fields,
                    precedence: None,
                    associativity: None,
                    production_id: ProductionId(production),
                });
            }
            grammar
        };
        let owner = |grammar: &Grammar| {
            for_grammar(grammar)
                .into_iter()
                .find(|owner| owner.owner == SymbolId(10))
        };
        for empty in [vec![Symbol::Epsilon], vec![]] {
            let owner = owner(&grammar(empty)).unwrap();
            assert!(owner.alternatives[0].rhs.is_empty());
            assert!(owner.alternatives[0].fields.is_empty());
            assert_eq!(owner.alternatives[1].rhs, [SymbolId(1)]);
            assert_eq!(owner.alternatives[1].fields[0].target, SymbolId(1));
        }
        for mixed in [
            vec![Symbol::Epsilon, Symbol::Terminal(SymbolId(2))],
            vec![Symbol::Terminal(SymbolId(2)), Symbol::Epsilon],
            vec![Symbol::Epsilon, Symbol::Epsilon],
        ] {
            assert_eq!(owner(&grammar(mixed.clone())), None, "{mixed:?}");
        }
        // A field cannot name the empty alternative.
        let mut bound = grammar(vec![Symbol::Epsilon]);
        bound.rules.get_mut(&SymbolId(10)).unwrap()[0].fields = vec![(FieldId(0), 0)];
        assert_eq!(owner(&bound), None);
    }
    fn repeat_fixture() -> Grammar {
        let mut grammar = Grammar::new("repeat_projection".into());
        // The repeat item is a named user rule (as `GrammarBuilder::rule`
        // registers it): unnamed rules are transparent hidden helpers
        // whose leaves the field schema expands, so an unnamed item
        // would not be a leaf projection target.
        grammar.rule_names.insert(SymbolId(11), "item".into());
        grammar.fields.insert(FieldId(1), "items".into());
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![
                Symbol::Terminal(SymbolId(2)),
                Symbol::Repeat(Box::new(Symbol::NonTerminal(SymbolId(11)))),
                Symbol::Terminal(SymbolId(3)),
            ],
            fields: vec![(FieldId(1), 1)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: SymbolId(11),
            rhs: vec![Symbol::Terminal(SymbolId(1))],
            fields: vec![],
            precedence: None,
            associativity: None,
            production_id: ProductionId(1),
        });
        grammar.normalize();
        grammar
    }
    #[test]
    fn test_repeat_projection_uses_retained_origin_not_helper_shape() {
        let grammar = repeat_fixture();
        let plan = for_grammar(&grammar);
        let owner = plan
            .iter()
            .find(|owner| owner.owner == SymbolId(10))
            .unwrap();
        let field = &owner.alternatives[0].fields[0];
        assert_eq!(field.name, "items");
        assert_eq!(field.target, SymbolId(11));
        assert_eq!(field.optional, None);
        let repeat = field.repeat.as_ref().unwrap();
        assert_eq!(repeat.helper, SymbolId(1011));
        assert_eq!(repeat.recursive_alternative, 0);
        assert_eq!(repeat.empty_alternative, 1);
        // Removing the retained record leaves an identical helper shape that
        // must not be rediscovered.
        let mut foreign = grammar.clone();
        foreign.repeat_field_origins.clear();
        assert!(
            !for_grammar(&foreign)
                .iter()
                .any(|owner| owner.owner == SymbolId(10)),
            "helper shape alone may not grant a repeat transition"
        );
    }
    #[test]
    fn test_repeat_projection_rejects_stale_carrier_alternatives() {
        let mut grammar = repeat_fixture();
        // Swap the carrier alternatives so the retained ordinals are stale.
        let helper = grammar.repeat_field_origins[0].helper();
        grammar.rules.get_mut(&helper).unwrap().swap(0, 1);
        assert!(
            !for_grammar(&grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(10))
        );
    }
    fn repeat_one_fixture() -> Grammar {
        let mut grammar = Grammar::new("repeat_one_projection".into());
        // The repeat item is a named user rule (as `GrammarBuilder::rule`
        // registers it): unnamed rules are transparent hidden helpers
        // whose leaves the field schema expands, so an unnamed item
        // would not be a leaf projection target.
        grammar.rule_names.insert(SymbolId(11), "item".into());
        grammar.fields.insert(FieldId(1), "items".into());
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![
                Symbol::Terminal(SymbolId(2)),
                Symbol::RepeatOne(Box::new(Symbol::NonTerminal(SymbolId(11)))),
                Symbol::Terminal(SymbolId(3)),
            ],
            fields: vec![(FieldId(1), 1)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: SymbolId(11),
            rhs: vec![Symbol::Terminal(SymbolId(1))],
            fields: vec![],
            precedence: None,
            associativity: None,
            production_id: ProductionId(1),
        });
        grammar.normalize();
        grammar
    }
    #[test]
    fn test_repeat_one_projection_admits_leaf_with_base_alternative() {
        // OneOrMore (`RepeatOne`) leaf origins are producer-recorded like
        // ZeroOrMore ones, but their non-recursive alternative is a single
        // item instead of an empty occurrence. The owner must be admitted
        // with the base alternative retained, never as an empty repeat.
        let grammar = repeat_one_fixture();
        assert_eq!(grammar.repeat_field_origins.len(), 1);
        assert_eq!(
            grammar.repeat_field_origins[0].kind(),
            adze_ir::RepeatKind::OneOrMore
        );
        let plan = for_grammar(&grammar);
        let owner = plan
            .iter()
            .find(|owner| owner.owner == SymbolId(10))
            .expect("leaf RepeatOne owner must be admitted");
        let field = &owner.alternatives[0].fields[0];
        assert_eq!(field.name, "items");
        assert_eq!(field.target, SymbolId(11));
        assert_eq!(field.optional, None);
        let repeat = field.repeat.as_ref().unwrap();
        assert_eq!(repeat.helper, SymbolId(1011));
        assert_eq!(repeat.recursive_alternative, 0);
        assert_eq!(repeat.empty_alternative, 1);
        // The base alternative holds the single item, never an empty
        // occurrence: zero targets remain impossible for OneOrMore.
        let carrier = &grammar.rules[&repeat.helper];
        assert_eq!(
            carrier[repeat.recursive_alternative].rhs,
            [
                Symbol::NonTerminal(repeat.helper),
                Symbol::NonTerminal(SymbolId(11))
            ]
        );
        assert_eq!(
            carrier[repeat.empty_alternative].rhs,
            [Symbol::NonTerminal(SymbolId(11))]
        );
        // A leaf RepeatOne item is not a nested-composite denial.
        assert!(unadmitted_nested_repeat_owners(&grammar).is_empty());
        // Removing the retained record leaves an identical helper shape
        // that must not be rediscovered.
        let mut foreign = grammar.clone();
        foreign.repeat_field_origins.clear();
        assert!(
            !for_grammar(&foreign)
                .iter()
                .any(|owner| owner.owner == SymbolId(10)),
            "helper shape alone may not grant a repeat-one transition"
        );
    }
    #[test]
    fn test_repeat_one_projection_rejects_stale_base_alternative() {
        let mut grammar = repeat_one_fixture();
        // Swap the carrier alternatives so the retained ordinals are stale.
        let helper = grammar.repeat_field_origins[0].helper();
        grammar.rules.get_mut(&helper).unwrap().swap(0, 1);
        assert!(
            !for_grammar(&grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(10))
        );
    }
    #[test]
    fn test_nested_composite_repeat_owner_is_not_admitted() {
        // Each nested composite inside Repeat is producer-recorded, yet
        // this projection must not invent a leaf target for it: the owner
        // is omitted (runtime then reports explicit Incomplete).
        for item in [
            Symbol::Choice(vec![
                Symbol::Terminal(SymbolId(1)),
                Symbol::Terminal(SymbolId(2)),
            ]),
            Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(1)))),
            Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(1)))),
            Symbol::RepeatOne(Box::new(Symbol::Terminal(SymbolId(1)))),
            Symbol::Sequence(vec![
                Symbol::Terminal(SymbolId(1)),
                Symbol::Terminal(SymbolId(2)),
            ]),
        ] {
            let mut grammar = Grammar::new("nested_repeat_projection".into());
            grammar.fields.insert(FieldId(1), "xs".into());
            grammar.add_rule(Rule {
                lhs: SymbolId(10),
                rhs: vec![Symbol::Repeat(Box::new(item.clone()))],
                fields: vec![(FieldId(1), 0)],
                precedence: None,
                associativity: None,
                production_id: ProductionId(0),
            });
            let sites = grammar.try_normalize_with_repeat_field_origins().unwrap();
            assert_eq!(sites.len(), 1, "producer records {item:?}");
            assert!(sites[0].is_nested_composite());
            assert!(
                !for_grammar(&grammar)
                    .iter()
                    .any(|owner| owner.owner == SymbolId(10)),
                "nested composite {item:?} must not be admitted as a leaf repeat"
            );
            assert_eq!(
                unadmitted_nested_repeat_owners(&grammar),
                vec![SymbolId(10)],
                "nested composite {item:?} must be classified for Incomplete"
            );
        }
        // A leaf repeat item is not a nested-composite denial.
        let mut grammar = Grammar::new("leaf_repeat_projection".into());
        grammar.fields.insert(FieldId(1), "xs".into());
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(1))))],
            fields: vec![(FieldId(1), 0)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        });
        grammar.normalize();
        assert!(unadmitted_nested_repeat_owners(&grammar).is_empty());
    }
    #[test]
    fn test_repeat_one_composite_item_is_not_admitted() {
        // A composite item inside RepeatOne is producer-recorded, yet this
        // projection admits leaf items only: the owner is omitted and keeps
        // the facts-only Unavailable split (the nested-composite Incomplete
        // classifier covers Repeat carriers; RepeatOne carriers stay
        // residual future work).
        for item in [
            Symbol::Choice(vec![
                Symbol::Terminal(SymbolId(1)),
                Symbol::Terminal(SymbolId(2)),
            ]),
            Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(1)))),
            Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(1)))),
            Symbol::RepeatOne(Box::new(Symbol::Terminal(SymbolId(1)))),
            Symbol::Sequence(vec![
                Symbol::Terminal(SymbolId(1)),
                Symbol::Terminal(SymbolId(2)),
            ]),
        ] {
            let mut grammar = Grammar::new("nested_repeat_one_projection".into());
            grammar.fields.insert(FieldId(1), "xs".into());
            grammar.add_rule(Rule {
                lhs: SymbolId(10),
                rhs: vec![Symbol::RepeatOne(Box::new(item.clone()))],
                fields: vec![(FieldId(1), 0)],
                precedence: None,
                associativity: None,
                production_id: ProductionId(0),
            });
            let sites = grammar.try_normalize_with_repeat_field_origins().unwrap();
            assert_eq!(sites.len(), 1, "producer records {item:?}");
            assert!(sites[0].is_nested_composite());
            assert_eq!(sites[0].kind(), adze_ir::RepeatKind::OneOrMore);
            assert!(
                !for_grammar(&grammar)
                    .iter()
                    .any(|owner| owner.owner == SymbolId(10)),
                "nested composite {item:?} must not be admitted as a leaf repeat-one"
            );
        }
    }
    /// One owner with a fielded repetition and a sibling fielded optional.
    ///
    /// The grammar is normalized (recording the producer origins) and then
    /// optimized, which is what splits a left-recursive repeat carrier into an
    /// entry helper plus a loop helper.
    fn optimized_mixed_fixture() -> Grammar {
        let mut grammar = Grammar::new("optimized_mixed_projection".into());
        grammar
            .rule_names
            .insert(SymbolId(10), "source_file".into());
        grammar.rule_names.insert(SymbolId(12), "note".into());
        grammar.fields.insert(FieldId(1), "items".into());
        grammar.fields.insert(FieldId(2), "note".into());
        for (id, name) in [
            (1, "letter"),
            (2, "open"),
            (3, "close"),
            (4, "word"),
            (5, "marker"),
        ] {
            grammar.tokens.insert(
                SymbolId(id),
                adze_ir::Token {
                    name: name.into(),
                    pattern: adze_ir::TokenPattern::String(name.into()),
                    fragile: false,
                },
            );
        }
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![
                Symbol::Terminal(SymbolId(2)),
                // A leaf repeat item: the producer records the exact token,
                // and the optimizer cannot substitute a unit rule for it.
                Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(1)))),
                Symbol::Terminal(SymbolId(3)),
                Symbol::Optional(Box::new(Symbol::NonTerminal(SymbolId(12)))),
            ],
            fields: vec![(FieldId(1), 1), (FieldId(2), 3)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        });
        grammar.add_rule(Rule {
            lhs: SymbolId(12),
            rhs: vec![Symbol::Terminal(SymbolId(4)), Symbol::Terminal(SymbolId(5))],
            fields: vec![],
            precedence: None,
            associativity: None,
            production_id: ProductionId(2),
        });
        grammar.normalize();
        adze_ir::GrammarOptimizer::new().optimize(&mut grammar);
        grammar
    }

    #[test]
    fn test_repeat_projection_admits_left_recursion_split_origin() {
        // `optimize()` rewrites the repeat carrier `H -> H item | eps` into an
        // entry `H -> ... loop` plus a loop helper. The retained origin keeps
        // the owner slot (entry) and the loop helper. Both are
        // producer-certified, so the projection must admit the site instead of
        // dropping the owner to facts-only `Unavailable`.
        let grammar = optimized_mixed_fixture();
        assert_eq!(
            grammar.repeat_field_origins.len(),
            1,
            "the optimizer must retain the moved origin"
        );
        let origin = &grammar.repeat_field_origins[0];
        let entry = origin.entry_helper();
        let helper = origin.helper();
        let target = super::leaf(origin.item()).expect("leaf item");
        assert_ne!(entry, helper, "optimizer must split entry from loop");
        let plan = for_grammar(&grammar);
        let owner = plan
            .iter()
            .find(|owner| owner.owner == SymbolId(10))
            .expect("the optimized owner must remain admitted");
        let alternative = &owner.alternatives[0];
        let items = alternative
            .fields
            .iter()
            .find(|field| field.name == "items")
            .expect("repeat occurrence");
        assert_eq!(items.target, target);
        let repeat = items.repeat.as_ref().expect("repeat carrier");
        // The owner's prepared slot names the entry helper; the carrier
        // alternatives are ordinals in the loop helper's rule list.
        assert_eq!(alternative.rhs[items.position], entry);
        assert_eq!(repeat.helper, helper);
        // The optimizer copies the loop alternatives under the entry while
        // inlining the unit wrapper, so both agree on the ordinals; the
        // recursive alternative stays item-first.
        assert_eq!(
            grammar.rules[&helper][repeat.recursive_alternative].rhs,
            [origin.item().clone(), Symbol::NonTerminal(helper)],
            "the transformed loop alternative is item-first"
        );
        let note = alternative
            .fields
            .iter()
            .find(|field| field.name == "note")
            .expect("optional occurrence");
        assert!(note.repeat.is_none());
        assert!(
            note.optional.is_some(),
            "the sibling optional keeps its carrier"
        );
    }

    #[test]
    fn test_repeat_projection_rejects_stale_split_carrier() {
        // After the entry/loop split the retained ordinals index the loop
        // helper. Reordering that loop must not leave the site admitted with
        // the wrong alternatives.
        let mut grammar = optimized_mixed_fixture();
        let helper = grammar.repeat_field_origins[0].helper();
        grammar.rules.get_mut(&helper).unwrap().swap(0, 1);
        assert!(
            !for_grammar(&grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(10)),
            "stale split-carrier ordinals must refuse the owner"
        );
        // A stale entry that no longer reaches the loop must also refuse: the
        // retained origin cannot certify a transition the prepared grammar
        // does not contain.
        let mut grammar = optimized_mixed_fixture();
        let entry = grammar.repeat_field_origins[0].entry_helper();
        for rule in grammar.rules.get_mut(&entry).unwrap().iter_mut() {
            rule.rhs.clear();
        }
        assert!(
            !for_grammar(&grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(10)),
            "an entry that does not reach the loop must refuse the owner"
        );
    }

    #[test]
    fn test_left_recursion_split_keeps_nested_repeat_owner_fail_closed() {
        // The same entry/loop rewrite can happen to a repeat whose item is a
        // nested composite. Denial must follow the entry wrapper; otherwise
        // the owner silently downgrades from explicit `Incomplete` to
        // facts-only `Unavailable`.
        let mut grammar = Grammar::new("optimized_nested_repeat".into());
        grammar.fields.insert(FieldId(1), "xs".into());
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![Symbol::Repeat(Box::new(Symbol::Choice(vec![
                Symbol::Terminal(SymbolId(1)),
                Symbol::Terminal(SymbolId(2)),
            ])))],
            fields: vec![(FieldId(1), 0)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(0),
        });
        grammar.normalize();
        adze_ir::GrammarOptimizer::new().optimize(&mut grammar);
        let owner = *grammar
            .rules
            .iter()
            .find(|(_, rules)| rules.iter().any(|rule| !rule.fields.is_empty()))
            .map(|(id, _)| id)
            .expect("the fielded owner survives optimization");
        assert!(!for_grammar(&grammar).iter().any(|plan| plan.owner == owner));
        assert_eq!(
            unadmitted_nested_repeat_owners(&grammar),
            vec![owner],
            "the split owner must stay classified for explicit Incomplete"
        );
    }

    #[test]
    fn test_projection_rejects_stale_origin_and_ambiguous_owner() {
        let mut grammar = fixture();
        let helper = *grammar.optional_origins.keys().next().unwrap();
        grammar
            .optional_origins
            .get_mut(&helper)
            .unwrap()
            .present_alternative = 1;
        assert!(
            !for_grammar(&grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(10))
        );
        let mut grammar = fixture();
        let rule = grammar.rules[&SymbolId(10)][0].clone();
        grammar.add_rule(rule);
        assert!(
            !for_grammar(&grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(10))
        );
    }

    /// One owner with two same-named field alternatives over distinct targets:
    /// `Payload -> number[value] | word[value]`.
    fn multi_alternative_fixture() -> Grammar {
        let mut grammar = Grammar::new("multi_alternative_projection".into());
        grammar.rule_names.insert(SymbolId(10), "Payload".into());
        grammar.fields.insert(FieldId(1), "value".into());
        for (production_id, target) in [(0u16, 1u16), (1, 2)] {
            grammar.add_rule(Rule {
                lhs: SymbolId(10),
                rhs: vec![Symbol::Terminal(SymbolId(target))],
                fields: vec![(FieldId(1), 0)],
                precedence: None,
                associativity: None,
                production_id: ProductionId(production_id),
            });
        }
        grammar.normalize();
        grammar
    }

    #[test]
    fn test_multi_alternative_owner_admits_one_program_per_alternative() {
        // The shared facts already compose across alternatives; the projection
        // must carry the same alternative dimension instead of refusing the
        // owner wholesale.
        let grammar = multi_alternative_fixture();
        let facts = crate::field_schema::field_semantics_for_grammar(&grammar);
        let fact = &facts[&SymbolId(10)]["value"];
        assert!(fact.required, "every alternative binds `value`");
        assert!(!fact.multiple, "`value` occurs once per alternative");
        assert_eq!(
            fact.targets,
            vec![Symbol::Terminal(SymbolId(1)), Symbol::Terminal(SymbolId(2))]
        );
        let plan = for_grammar(&grammar);
        let owner = plan
            .iter()
            .find(|owner| owner.owner == SymbolId(10))
            .expect("a fully encoded multi-alternative owner is admitted");
        assert_eq!(owner.alternatives.len(), 2, "one program per alternative");
        for (alternative, target) in owner.alternatives.iter().zip([1u16, 2]) {
            assert_eq!(alternative.rhs, vec![SymbolId(target)]);
            assert_eq!(alternative.fields.len(), 1);
            let field = &alternative.fields[0];
            assert_eq!(field.name, "value");
            assert_eq!(field.position, 0);
            assert_eq!(field.target, SymbolId(target));
            assert_eq!(field.optional, None);
            assert_eq!(field.repeat, None);
            assert_eq!(field.transparent, None);
        }
    }

    #[test]
    fn test_multi_alternative_owner_refuses_an_unencodable_alternative() {
        // The second alternative's hidden wrapper has two all-leaf alternatives,
        // so the declared target is ambiguous. Admitting the first alternative
        // alone would under-promise the shared fact, so the owner is refused.
        let mut grammar = multi_alternative_fixture();
        grammar.rule_names.insert(SymbolId(12), "_Hidden".into());
        for (production_id, target) in [(2u16, 2u16), (3, 3)] {
            grammar.add_rule(Rule {
                lhs: SymbolId(12),
                rhs: vec![Symbol::Terminal(SymbolId(target))],
                fields: vec![],
                precedence: None,
                associativity: None,
                production_id: ProductionId(production_id),
            });
        }
        let mut rule = grammar.rules[&SymbolId(10)][1].clone();
        rule.rhs = vec![Symbol::NonTerminal(SymbolId(12))];
        grammar.rules.get_mut(&SymbolId(10)).unwrap()[1] = rule;
        assert!(
            !for_grammar(&grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(10)),
            "an unencodable alternative must refuse the whole owner"
        );
    }

    #[test]
    fn test_multi_alternative_owner_refuses_a_stale_alternative_origin() {
        // An origin naming an alternative the prepared owner does not have is
        // stale provenance: the recorded transition cannot be placed, so the
        // owner is refused rather than admitted without it.
        let mut grammar = fixture();
        assert_eq!(grammar.optional_field_origins.len(), 1);
        grammar.optional_field_origins[0].source_rule.alternative = 1;
        assert!(
            !for_grammar(&grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(10)),
            "an unknown alternative index must refuse the owner"
        );
    }

    #[test]
    fn test_origin_in_range_but_pointing_at_a_different_alternative_is_stale() {
        // Both alternatives bind 'value', but only the first uses the optional
        // carrier. Pointing its origin at the word cannot authorize the owner.
        let mut grammar = fixture();
        grammar.rule_names.insert(SymbolId(10), "Payload".into());
        grammar.add_rule(Rule {
            lhs: SymbolId(10),
            rhs: vec![Symbol::Terminal(SymbolId(2))],
            fields: vec![(FieldId(0), 0)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(3),
        });
        let admitted = |grammar: &Grammar| {
            for_grammar(grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(10))
        };
        assert!(admitted(&grammar));
        grammar.optional_field_origins[0].source_rule.alternative = 1;
        assert!(!admitted(&grammar));
    }

    /// The enum-variant shape: the owner alternative is one hidden wrapper and
    /// every declared field lives on that wrapper's own all-leaf rule.
    fn hidden_variant_fixture() -> Grammar {
        let mut grammar = Grammar::new("hidden_variant_projection".into());
        grammar.rule_names.insert(SymbolId(11), "Payload".into());
        grammar
            .rule_names
            .insert(SymbolId(12), "_Payload_Number".into());
        grammar
            .rule_names
            .insert(SymbolId(13), "_Payload_Word".into());
        grammar.fields.insert(FieldId(1), "value".into());
        for (production_id, helper) in [(0u16, 12u16), (1, 13)] {
            grammar.add_rule(Rule {
                lhs: SymbolId(11),
                rhs: vec![Symbol::NonTerminal(SymbolId(helper))],
                fields: vec![],
                precedence: None,
                associativity: None,
                production_id: ProductionId(production_id),
            });
        }
        for (production_id, lhs, target) in [(2u16, 12u16, 1u16), (3, 13, 2)] {
            grammar.add_rule(Rule {
                lhs: SymbolId(lhs),
                rhs: vec![Symbol::Terminal(SymbolId(target))],
                fields: vec![(FieldId(1), 0)],
                precedence: None,
                associativity: None,
                production_id: ProductionId(production_id),
            });
        }
        grammar.normalize();
        grammar
    }

    #[test]
    fn test_conflicting_names_on_one_edge_refuse_direct_and_hoisted_owners() {
        // One native FIELD edge cannot transport two distinct names. Refuse
        // that program here before the generated descriptor becomes invalid.
        for (mut grammar, owner, binding) in [
            (multi_alternative_fixture(), SymbolId(10), SymbolId(10)),
            (hidden_variant_fixture(), SymbolId(11), SymbolId(12)),
        ] {
            grammar.fields.insert(FieldId(2), "other".into());
            grammar.rules.get_mut(&binding).unwrap()[0]
                .fields
                .push((FieldId(2), 0));
            let program = for_grammar(&grammar);
            assert!(
                !program
                    .iter()
                    .any(|plan| plan.owner == owner || plan.owner == binding)
            );
        }
    }

    #[test]
    fn test_transparent_transition_requires_an_admitted_helper_program() {
        // Payload -> _Outer[value] | word[value], _Outer -> num _Inner,
        // _Inner -> num[value]. A resolved target alone cannot authorize
        // the outer transition when the nested helper cannot be encoded.
        let mut grammar = multi_alternative_fixture();
        grammar.rule_names.insert(SymbolId(12), "_Outer".into());
        grammar.rule_names.insert(SymbolId(13), "_Inner".into());
        let inner = grammar.rules[&SymbolId(10)][0].clone();
        grammar.rules.get_mut(&SymbolId(10)).unwrap()[0].rhs[0] = Symbol::NonTerminal(SymbolId(12));
        grammar.add_rule(Rule {
            lhs: SymbolId(12),
            rhs: vec![
                Symbol::Terminal(SymbolId(1)),
                Symbol::NonTerminal(SymbolId(13)),
            ],
            fields: vec![],
            production_id: ProductionId(2),
            ..inner.clone()
        });
        grammar.add_rule(Rule {
            lhs: SymbolId(13),
            production_id: ProductionId(3),
            ..inner
        });
        let plan = for_grammar(&grammar);
        assert!(!plan.iter().any(|owner| owner.owner == SymbolId(12)));
        assert!(!plan.iter().any(|owner| owner.owner == SymbolId(10)));
    }

    #[test]
    fn test_hidden_variant_owner_admits_the_explicit_helper_transition() {
        // `Payload.value` is hoisted from the hidden variant rule by the shared
        // fact analyzer. The projection must carry that transition explicitly
        // (helper plus inner slot), never infer it from the helper's shape.
        let grammar = hidden_variant_fixture();
        let facts = crate::field_schema::field_semantics_for_grammar(&grammar);
        let fact = &facts[&SymbolId(11)]["value"];
        assert!(fact.required, "both variants bind `value`");
        assert_eq!(
            fact.targets,
            vec![Symbol::Terminal(SymbolId(1)), Symbol::Terminal(SymbolId(2))]
        );
        let plan = for_grammar(&grammar);
        let owner = plan
            .iter()
            .find(|owner| owner.owner == SymbolId(11))
            .expect("the enum owner is admitted");
        assert_eq!(owner.alternatives.len(), 2);
        for (alternative, (helper, target)) in
            owner.alternatives.iter().zip([(12u16, 1u16), (13, 2)])
        {
            assert_eq!(alternative.rhs, vec![SymbolId(helper)]);
            assert_eq!(alternative.fields.len(), 1);
            let field = &alternative.fields[0];
            assert_eq!(field.name, "value");
            assert_eq!(field.target, SymbolId(target));
            assert_eq!(field.optional, None);
            assert_eq!(field.repeat, None);
            assert_eq!(
                field.transparent,
                Some(TransparentCarrier {
                    helper: SymbolId(helper),
                    position: 0,
                })
            );
        }
        // The variant wrapper keeps its own single-alternative program too.
        for (helper, target) in [(12u16, 1u16), (13, 2)] {
            let wrapper = plan
                .iter()
                .find(|owner| owner.owner == SymbolId(helper))
                .expect("hidden wrapper stays admitted on its own facts");
            assert_eq!(wrapper.alternatives.len(), 1);
            assert_eq!(wrapper.alternatives[0].fields[0].target, SymbolId(target));
            assert_eq!(wrapper.alternatives[0].fields[0].transparent, None);
        }
    }

    #[test]
    fn test_hidden_variant_owner_refuses_an_ambiguous_helper_alternative() {
        // Two all-leaf alternatives under the hidden wrapper make the target
        // ambiguous. The owner must be refused instead of silently admitting
        // only the variants whose target happened to be resolvable.
        let mut grammar = hidden_variant_fixture();
        grammar.add_rule(Rule {
            lhs: SymbolId(13),
            rhs: vec![Symbol::Terminal(SymbolId(3))],
            fields: vec![(FieldId(1), 0)],
            precedence: None,
            associativity: None,
            production_id: ProductionId(4),
        });
        assert!(
            !for_grammar(&grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(11)),
            "an alternative whose target cannot be encoded refuses the owner"
        );
        // A third, unfielded alternative makes the name optional. The first
        // variant already covers the other helper's target kind. Matching the
        // aggregate facts must not disguise that missing projection as absence.
        grammar.rules.get_mut(&SymbolId(13)).unwrap()[0].rhs[0] = Symbol::Terminal(SymbolId(1));
        grammar.rules.get_mut(&SymbolId(13)).unwrap()[1].rhs =
            vec![Symbol::Terminal(SymbolId(1)), Symbol::Terminal(SymbolId(2))];
        grammar.add_rule(Rule {
            lhs: SymbolId(11),
            rhs: vec![Symbol::Terminal(SymbolId(3))],
            fields: vec![],
            precedence: None,
            associativity: None,
            production_id: ProductionId(5),
        });
        let facts = crate::field_schema::field_semantics_for_grammar(&grammar);
        assert!(!facts[&SymbolId(11)]["value"].required);
        assert!(
            !for_grammar(&grammar)
                .iter()
                .any(|owner| owner.owner == SymbolId(11))
        );
    }
}
