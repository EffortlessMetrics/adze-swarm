//! Expose concrete elements of a compiler-declared Vec as document children.
//!
//! Check the complete carrier before moving any nodes. A program may enter
//! only the listed helper identities. Element subtrees and aliases are opaque.
//! Positions are assigned in the same preorder as the flat tree builder.

use super::field_projection::hidden_unary_holds;
use super::source_nodes::{SourceNode, SourceNodes};
use super::*;
use crate::generated_schema::{
    GeneratedFieldOccurrence, GeneratedFieldProjectionV1, GeneratedOwnerAlternative,
    GeneratedOwnerProjection, GeneratedVector,
};
use adze_tablegen::field_projection::OwnerAlternative;

pub(super) type Bindings = BTreeMap<NodeId, Option<Selection>>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Selection {
    ordinal: usize,
    pub(super) groups: Vec<Group>,
}

/// Enough information for typed extraction to recover one constructor slot.
/// Elements themselves live only in the selected tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Group {
    position: usize,
    count: usize,
    separator: Option<SymbolId>,
    /// The list ends with a separator that no element follows.
    pub(super) trailing: bool,
    pub(super) children: Range<usize>,
    pub(super) symbol: SymbolId,
    /// An absent `Option` list has no label. An empty list has one.
    pub(super) labelled: bool,
    pub(super) field: &'static str,
    pub(super) element: &'static str,
    pub(super) bytes: Range<usize>,
    pub(super) points: PointRange,
}

impl Selection {
    /// Match source slots against the expanded document using the same
    /// checked FIELD interpreter as ordinary direct and optional bindings.
    pub(super) fn expand(&self, alternatives: &[OwnerAlternative]) -> Option<OwnerAlternative> {
        let source = alternatives.get(self.ordinal)?;
        let mut rule = OwnerAlternative {
            rhs: Vec::new(),
            fields: Vec::new(),
        };
        for (slot, symbol) in source.rhs.iter().enumerate() {
            let mut fields = source.fields.iter().filter(|field| field.position == slot);
            if let Some(group) = self.groups.iter().find(|group| group.position == slot) {
                let mut field = fields.next()?.clone();
                if fields.next().is_some() || field.name != group.field {
                    return None;
                }
                field.optional = None;
                field.repeat = None;
                field.transparent = None;
                for index in 0..group.count {
                    if index > 0
                        && let Some(separator) = group.separator
                    {
                        rule.rhs.push(separator);
                    }
                    field.position = rule.rhs.len();
                    rule.rhs.push(field.target);
                    rule.fields.push(field.clone());
                }
                if group.trailing {
                    rule.rhs.push(group.separator?);
                }
            } else {
                for field in fields {
                    let mut field = field.clone();
                    field.position = rule.rhs.len();
                    rule.fields.push(field);
                }
                rule.rhs.push(*symbol);
            }
        }
        Some(rule)
    }
}

fn extra(language: &LanguageMetadata, node: &SourceNode) -> bool {
    language
        .display_kind(node.symbol_id, node.alias_symbol_id)
        .is_some_and(NodeKind::is_extra)
}

/// Return the checked groups and the number of nodes left in the tree.
pub(super) fn prepare(
    nodes: &mut SourceNodes<'_>,
    program: &GeneratedFieldProjectionV1,
    language: &LanguageMetadata,
    positions: &SourceLineIndex,
) -> (Bindings, usize) {
    let programs: BTreeMap<_, _> = program.owners.iter().map(|p| (p.owner, p)).collect();
    let vectors: BTreeMap<_, _> = programs
        .iter()
        .filter(|(_, owner)| {
            owner
                .alternatives
                .iter()
                .flat_map(|a| a.fields)
                .any(|field| field.repeat.is_some() && field.transparent.is_some())
        })
        .collect();
    let mut bindings = Bindings::new();
    let mut pending = vec![nodes.root()];
    let mut index = 0;
    while let Some(row) = pending.pop() {
        if let Some(owner) = nodes
            .node(row)
            .and_then(|node| vectors.get(&node.symbol_id.0))
        {
            let selected = promote(nodes, row, owner, &programs, language, positions);
            bindings.insert(NodeId::new(index), selected);
        }
        index += 1;
        pending.extend(nodes.children(row).iter().rev());
    }
    (bindings, index)
}

/// Match the same producer-declared unary elisions as ordinary fields.
/// At this stage an optional vector still leads to its entry, and a
/// vector's transparent transition describes an element, never a sibling.
fn elided_child(
    field: &GeneratedFieldOccurrence,
    expected: u16,
    actual: u16,
    programs: &BTreeMap<u16, &GeneratedOwnerProjection>,
) -> bool {
    if let Some(optional) = field.optional {
        return optional.helper == expected
            && actual == field.repeat.map_or(field.target, |r| r.entry);
    }
    field.repeat.is_none()
        && actual == field.target
        && field
            .transparent
            .is_some_and(|t| t.helper == expected && t.position == 0)
        && matches!(
            programs.get(&expected).map(|owner| owner.alternatives),
            Some([rule]) if rule.rhs == [actual]
        )
}

/// See [`hidden_unary_holds`].
fn hidden_child(
    language: &LanguageMetadata,
    programs: &BTreeMap<u16, &GeneratedOwnerProjection>,
    helper: u16,
    actual: u16,
) -> bool {
    hidden_unary_holds(language, SymbolId(helper), SymbolId(actual), |id| {
        let rules = programs.get(&id.0).map(|owner| owner.alternatives);
        rules
            .into_iter()
            .flatten()
            .filter_map(|rule| match rule.rhs {
                [symbol] if rule.fields.is_empty() => Some(SymbolId(*symbol)),
                _ => None,
            })
    })
}

fn promote(
    nodes: &mut SourceNodes<'_>,
    row: usize,
    owner: &GeneratedOwnerProjection,
    programs: &BTreeMap<u16, &GeneratedOwnerProjection>,
    language: &LanguageMetadata,
    positions: &SourceLineIndex,
) -> Option<Selection> {
    let children: Vec<_> = nodes
        .children(row)
        .iter()
        .enumerate()
        .filter_map(|(index, &child)| Some((index, child, nodes.node(child)?)))
        .filter(|(_, _, child)| !extra(language, child))
        .collect();
    let describes = |rule: &GeneratedOwnerAlternative, elided: bool| {
        rule.rhs.len() == children.len()
            && rule.rhs.iter().zip(&children).enumerate().all(
                |(slot, (expected, (_, _, child)))| {
                    let mut fields = rule.fields.iter().filter(|field| field.position == slot);
                    let actual = child.symbol_id.0;
                    actual == *expected
                        || (elided
                            && fields.clone().next().is_none()
                            && hidden_child(language, programs, *expected, actual))
                        || fields.any(|field| elided_child(field, *expected, actual, programs))
                },
            )
    };
    // An exact alternative wins over one that only matches through an omitted
    // hidden helper, as in `alternative_for`.
    let elided = !owner.alternatives.iter().any(|rule| describes(rule, false));
    let mut matches = owner
        .alternatives
        .iter()
        .enumerate()
        .filter(|(_, rule)| describes(rule, elided));
    let (ordinal, rule) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let mut plans = BTreeMap::new();
    for field in rule
        .fields
        .iter()
        .filter(|f| f.repeat.is_some() && f.transparent.is_some())
    {
        let vector = GeneratedVector::checked(owner.owner, field, programs)?;
        let (index, child, _) = *children.get(field.position)?;
        let (steps, trailing) = steps(nodes, child, field, vector, language)?;
        plans.insert(index, (field, vector, steps, trailing));
    }
    let mut groups = Vec::new();
    let old = nodes.children(row).to_vec();
    let mut new = Vec::with_capacity(old.len());
    for (index, child) in old.into_iter().enumerate() {
        let Some((field, vector, steps, trailing)) = plans.remove(&index) else {
            new.push(child);
            continue;
        };
        let start = new.len();
        let carrier = nodes.node(child)?;
        let symbol = carrier.symbol_id;
        let mut bytes = carrier.bytes.clone();
        let labelled = nodes.field_name(child).is_some();
        let name = nodes.field(field.name);
        let mut pending = vec![child];
        let mut count = 0;
        // The checked preorder has one step per visited node. Move each
        // child exactly once, preserving extras and delimiters in place.
        for step in steps {
            let child = pending.pop()?;
            match step {
                Step::Expand => pending.extend(nodes.children(child).iter().rev()),
                Step::Preserve => new.push(child),
                Step::Element => {
                    nodes.set_field(child, name);
                    new.push(child);
                    count += 1;
                }
            }
        }
        // The empty rest of a one-element list lies behind the next extra. The
        // list itself ends with its last element or separator.
        let last = new
            .iter()
            .skip(start)
            .filter_map(|&child| nodes.node(child))
            .rfind(|child| !extra(language, child));
        if let Some(last) = last {
            bytes.end = last.bytes.end;
        }
        groups.push(Group {
            position: field.position,
            count,
            separator: vector.separator.map(|(_, id)| SymbolId(id)),
            trailing,
            children: start..new.len(),
            // Reconstructed nonempty groups contain elements directly.
            // Retain the optional helper only when absence was selected.
            symbol: if count == 0 {
                symbol
            } else {
                SymbolId(vector.repeat.entry)
            },
            labelled: labelled || count > 0,
            field: field.name,
            element: vector.element,
            points: positions.point_range(bytes.clone()),
            bytes,
        });
    }
    nodes.replace_children(row, new);
    Some(Selection { ordinal, groups })
}

#[derive(Clone, Copy)]
enum Role {
    Optional,
    Entry,
    Loop,
    Pair,
    Element,
    Preserve,
}

enum Step {
    Expand,
    Element,
    Preserve,
}

fn steps(
    nodes: &SourceNodes<'_>,
    root: usize,
    field: &GeneratedFieldOccurrence,
    vector: GeneratedVector,
    language: &LanguageMetadata,
) -> Option<(Vec<Step>, bool)> {
    let entry = vector.repeat.entry;
    let helper = vector.repeat.helper;
    let first = (field.target, Some(vector.element), Role::Element);
    let mut inner = None;
    let start = if let Some(optional) = field.optional
        && nodes.node(root)?.symbol_id.0 == optional.helper
    {
        // The label is on the helper for a list that may be empty, and on
        // the entry inside it for an `Option` around a list.
        inner = nodes.field_name(root).is_none().then_some(field.name);
        let outer = inner.is_none().then_some(field.name);
        (optional.helper, outer, Role::Optional)
    } else {
        (entry, Some(field.name), Role::Entry)
    };
    let mut pending = vec![(root, start)];
    let mut steps = Vec::new();
    let mut trailing = false;
    while let Some((row, (expected, tag, role))) = pending.pop() {
        let node = nodes.node(row)?;
        if node.symbol_id.0 != expected || nodes.field_name(row) != tag {
            return None;
        }
        match role {
            Role::Element => {
                steps.push(Step::Element);
                continue;
            }
            Role::Preserve => {
                steps.push(Step::Preserve);
                continue;
            }
            _ if node.alias_symbol_id.is_some() => return None,
            _ => {}
        }
        let children = nodes.children(row);
        let width = children
            .iter()
            .filter_map(|&child| nodes.node(child))
            .filter(|child| !extra(language, child))
            .count();
        let expected: &[_] = match (role, vector.separator, width) {
            (Role::Optional, _, 0) | (Role::Loop, Some(_), 0) => &[],
            (Role::Optional, _, 1) => &[(entry, inner, Role::Entry)],
            (Role::Entry, None, 1) => &[first],
            (Role::Entry, None, 2) => &[
                (entry, None, Role::Entry),
                (field.target, None, Role::Element),
            ],
            (Role::Entry, Some(_), 2) => &[first, (helper, None, Role::Loop)],
            (Role::Entry, Some((_, separator)), 3) if vector.trailing => {
                trailing = true;
                &[
                    first,
                    (helper, None, Role::Loop),
                    (separator, None, Role::Preserve),
                ]
            }
            (Role::Loop, Some((pair, _)), 2) => {
                &[(helper, None, Role::Loop), (pair, None, Role::Pair)]
            }
            (Role::Pair, Some((_, separator)), 2) => &[(separator, None, Role::Preserve), first],
            _ => return None,
        };
        // Push children in reverse, pairing only non-extras with RHS slots.
        let mut slots = expected.iter().rev().copied();
        for &child in children.iter().rev() {
            let node = nodes.node(child)?;
            let step = if extra(language, node) {
                (node.symbol_id.0, None, Role::Preserve)
            } else {
                slots.next()?
            };
            pending.push((child, step));
        }
        steps.push(Step::Expand);
    }
    Some((steps, trailing))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated_schema::GeneratedTransparentCarrier;

    #[test]
    fn vector_sibling_needs_a_single_declared_unary_elision() {
        const UNARY: GeneratedOwnerAlternative = GeneratedOwnerAlternative {
            rhs: &[6],
            fields: &[],
        };
        const PAIR: GeneratedOwnerAlternative = GeneratedOwnerAlternative {
            rhs: &[6, 6],
            fields: &[],
        };
        let field = GeneratedFieldOccurrence {
            name: "head",
            position: 0,
            target: 6,
            optional: None,
            repeat: None,
            transparent: Some(GeneratedTransparentCarrier {
                helper: 2,
                position: 0,
            }),
        };
        let matches = |alternatives: &'static [GeneratedOwnerAlternative], actual| {
            let helper = GeneratedOwnerProjection {
                owner: 2,
                alternatives,
            };
            elided_child(&field, 2, actual, &BTreeMap::from([(2, &helper)]))
        };
        assert!(matches(&[UNARY], 6));
        assert!(!matches(&[UNARY], 7));
        assert!(!matches(&[PAIR], 6));
        assert!(!matches(&[UNARY, UNARY], 6));
        assert!(!elided_child(&field, 2, 6, &BTreeMap::new()));
    }
}
