//! Canonical first-slice selected-node projection programs.
//!
//! Only allocation-time optional origins grant transparent carrier traversal.
//! Unsupported alternatives and composite origins are omitted, never guessed.
//! In particular, producer-recorded nested composite repeat items
//! (`Choice`/`Optional`/`Repeat`/`RepeatOne` inside `Repeat`, see
//! `adze_ir::RepeatFieldOrigin::is_nested_composite`) are not admitted by
//! revision 2 here, nor by the stacked revision-3 repeat carrier (PR #1300
//! design, leaf items only): their owners are omitted from this program,
//! classified by [`unadmitted_nested_repeat_owners`], and reported by the
//! CompleteIR runtime as explicit `FieldProjectionError::Incomplete`
//! (fail-closed), never as a silent empty field. A future revision 4 may
//! admit them; until then omission plus `Incomplete` is the contract.
use adze_ir::{Grammar, Symbol, SymbolId};

/// Shared projection interpretation revision. Revision 2 certifies direct FIELD
/// observations for admitted single-rule owners with no optional transitions.
pub const FIELD_PROJECTION_REVISION: u32 = 2;

/// One original field occurrence in an unambiguous prepared owner rule.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldOccurrence {
    /// Canonical field name.
    pub name: String,
    /// Physical RHS slot (excluding non-RHS extras).
    pub position: usize,
    /// Original grammar identity of the actual selected target.
    pub target: SymbolId,
    /// Explicit optional carrier, if this occurrence may be absent.
    pub optional: Option<OptionalCarrier>,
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
/// One admitted single-rule owner.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerProjection {
    /// Original grammar owner identity.
    pub owner: SymbolId,
    /// Prepared RHS identities, before native unary carrier elision.
    pub rhs: Vec<SymbolId>,
    /// Ordered source field occurrences.
    pub fields: Vec<FieldOccurrence>,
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
#[must_use]
pub fn unadmitted_nested_repeat_owners(grammar: &Grammar) -> Vec<SymbolId> {
    use crate::field_schema::{AuxShape, aux_shape};
    let mut denied = Vec::new();
    for (owner, rules) in &grammar.rules {
        // Any alternative can carry the fielded nested repeat; admission
        // (`for_grammar`) only certifies single-rule owners, but denial
        // must not silently downgrade a multi-alternative owner to
        // facts-only `Unavailable`.
        let is_denied = rules.iter().any(|rule| {
            rule.fields.iter().any(|(field, position)| {
                if !grammar.fields.contains_key(field) {
                    return false;
                }
                let Some(Symbol::NonTerminal(helper)) = rule.rhs.get(*position) else {
                    return false;
                };
                let Some(carrier) = grammar.rules.get(helper) else {
                    return false;
                };
                // Carrier must be a repeat: one epsilon alternative plus one
                // self-recursive alternative. A wider recursive alternative
                // is a sequence item, itself composite.
                let has_empty = carrier
                    .iter()
                    .any(|alt| alt.rhs.is_empty() || alt.rhs == [Symbol::Epsilon]);
                if !has_empty {
                    return false;
                }
                carrier.iter().any(|alt| {
                    match alt.rhs.as_slice() {
                        [Symbol::NonTerminal(head), item] if head == helper => {
                            match item {
                                // A leaf item is an ordinary (rev3-candidate) repeat.
                                Symbol::Terminal(_) | Symbol::External(_) => false,
                                Symbol::NonTerminal(inner) => {
                                    // A named nonterminal is a user leaf item
                                    // (`Repeat(NonTerminal)`), even when its own
                                    // alternatives are choice-shaped; only an
                                    // unnamed generated aux helper denotes a
                                    // nested composite item. Unnamed ambiguous
                                    // shapes stay fail-closed (denial only).
                                    *inner != *helper
                                        && !grammar.rule_names.contains_key(inner)
                                        && !matches!(aux_shape(grammar, *inner), AuxShape::Opaque)
                                }
                                _ => true,
                            }
                        }
                        [Symbol::NonTerminal(head), ..] if head == helper => true,
                        _ => false,
                    }
                })
            })
        });
        if is_denied {
            denied.push(*owner);
        }
    }
    denied
}
/// Derive the shared program from retained producer provenance.
///
/// A missing owner is explicitly unsupported by this first slice. In particular,
/// legacy shape/name classification grants facts but never projection capability.
#[must_use]
pub fn for_grammar(grammar: &Grammar) -> Vec<OwnerProjection> {
    let schema = crate::field_schema::field_semantics_for_grammar(grammar);
    // Fail-closed: nested-composite repeat owners are never admitted,
    // even where the fact analyzer would resolve their field to the
    // repeat helper itself (sequence items). See the classifier docs.
    let denied = unadmitted_nested_repeat_owners(grammar);
    let mut owners = Vec::new();
    for (owner, rules) in &grammar.rules {
        if rules.len() != 1
            || grammar.optional_origins.contains_key(owner)
            || denied.contains(owner)
        {
            continue;
        }
        let rule = &rules[0];
        let Some(rhs) = rule.rhs.iter().map(leaf).collect::<Option<Vec<_>>>() else {
            continue;
        };
        let mut bindings = rule.fields.clone();
        for origin in &grammar.optional_field_origins {
            if origin.source_rule.owner == *owner && origin.source_rule.alternative == 0 {
                let binding = (origin.field, origin.lowered_rhs_position);
                if rule.rhs.get(binding.1) == Some(&Symbol::NonTerminal(origin.helper))
                    && !bindings.contains(&binding)
                {
                    bindings.push(binding);
                }
            }
        }
        bindings.sort_by_key(|(_, position)| *position);
        let mut fields = Vec::new();
        let mut supported = true;
        let mut occurrences = std::collections::BTreeSet::new();
        for (field, position) in bindings {
            if !occurrences.insert((field.0, position)) {
                supported = false;
                break;
            }
            let Some(name) = grammar.fields.get(&field) else {
                supported = false;
                break;
            };
            let Some(symbol) = rule.rhs.get(position) else {
                supported = false;
                break;
            };
            let Some(id) = leaf(symbol) else {
                supported = false;
                break;
            };
            let (target, optional) = if let Some(origin) = grammar.optional_origins.get(&id) {
                let Some(target) = leaf(&origin.present) else {
                    supported = false;
                    break;
                };
                if grammar.optional_origins.contains_key(&target) {
                    supported = false;
                    break;
                }
                let Some(carrier_rules) = grammar.rules.get(&id) else {
                    supported = false;
                    break;
                };
                let present_ok = carrier_rules
                    .get(origin.present_alternative)
                    .is_some_and(|rule| rule.rhs == [origin.present.clone()]);
                let empty_ok = carrier_rules
                    .get(origin.empty_alternative)
                    .is_some_and(|rule| rule.rhs.is_empty() || rule.rhs == [Symbol::Epsilon]);
                if !present_ok
                    || !empty_ok
                    || origin.present_alternative == origin.empty_alternative
                {
                    supported = false;
                    break;
                }
                (
                    target,
                    Some(OptionalCarrier {
                        helper: id,
                        present_alternative: origin.present_alternative,
                        empty_alternative: origin.empty_alternative,
                    }),
                )
            } else {
                (id, None)
            };
            // A legacy helper resolved by the fact analyzer is not a direct
            // target and has no producer-proven carrier transition.
            if !schema
                .get(owner)
                .and_then(|fields| fields.get(name))
                .is_some_and(|fact| {
                    fact.targets
                        .iter()
                        .any(|symbol| leaf(symbol) == Some(target))
                })
            {
                supported = false;
                break;
            }
            fields.push(FieldOccurrence {
                name: name.clone(),
                position,
                target,
                optional,
            });
        }
        if supported {
            owners.push(OwnerProjection {
                owner: *owner,
                rhs,
                fields,
            });
        }
    }
    owners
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
}
