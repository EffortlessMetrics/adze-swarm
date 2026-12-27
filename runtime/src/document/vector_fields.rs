//! Expose concrete elements of a compiler-declared Vec as document children.
//!
//! Check the complete carrier before moving any nodes. A program may enter
//! only the listed helper identities. Element subtrees and aliases are opaque.
//! Positions are assigned in the same preorder as the flat tree builder.

use super::*;
use crate::generated_schema::{
    GeneratedFieldOccurrence, GeneratedFieldProjectionV1, GeneratedOwnerProjection, GeneratedVector,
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
    trailing: bool,
    pub(super) children: Range<usize>,
    pub(super) symbol: SymbolId,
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

fn extra(language: &LanguageMetadata, node: &ParseNode) -> bool {
    language
        .display_kind(node.symbol_id, node.alias_symbol_id)
        .is_some_and(NodeKind::is_extra)
}

pub(super) fn prepare(
    root: &mut ParseNode,
    program: &GeneratedFieldProjectionV1,
    language: &LanguageMetadata,
    positions: &SourceLineIndex,
) -> Bindings {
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
    let mut pending = vec![root];
    let mut index = 0;
    while let Some(node) = pending.pop() {
        if let Some(owner) = vectors.get(&node.symbol_id.0) {
            let selected = promote(node, owner, &programs, language, positions);
            bindings.insert(NodeId::new(index), selected);
        }
        index += 1;
        pending.extend(node.children.iter_mut().rev());
    }
    bindings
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

fn promote(
    node: &mut ParseNode,
    owner: &GeneratedOwnerProjection,
    programs: &BTreeMap<u16, &GeneratedOwnerProjection>,
    language: &LanguageMetadata,
    positions: &SourceLineIndex,
) -> Option<Selection> {
    let children: Vec<_> = node
        .children
        .iter()
        .enumerate()
        .filter(|(_, child)| !extra(language, child))
        .collect();
    let mut matches =
        owner.alternatives.iter().enumerate().filter(|(_, rule)| {
            rule.rhs.len() == children.len()
                && rule.rhs.iter().zip(&children).enumerate().all(
                    |(slot, (expected, (_, child)))| {
                        child.symbol_id.0 == *expected
                            || rule.fields.iter().any(|field| {
                                field.position == slot
                                    && elided_child(field, *expected, child.symbol_id.0, programs)
                            })
                    },
                )
        });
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
        let (index, child) = *children.get(field.position)?;
        let (steps, trailing) = steps(child, field, vector, language)?;
        plans.insert(index, (field, vector, steps, trailing));
    }
    let mut groups = Vec::new();
    for (index, child) in std::mem::take(&mut node.children).into_iter().enumerate() {
        let Some((field, vector, steps, trailing)) = plans.remove(&index) else {
            node.children.push(child);
            continue;
        };
        let start = node.children.len();
        let symbol = child.symbol_id;
        let bytes = child.start_byte..child.end_byte;
        let mut pending = vec![child];
        let mut count = 0;
        // The checked preorder has one step per visited node. Move each
        // child exactly once, preserving extras and delimiters in place.
        for step in steps {
            let mut child = pending.pop()?;
            match step {
                Step::Expand => {
                    pending.extend(std::mem::take(&mut child.children).into_iter().rev())
                }
                Step::Preserve => node.children.push(child),
                Step::Element => {
                    child.field_name = Some(field.name.to_owned());
                    node.children.push(child);
                    count += 1;
                }
            }
        }
        groups.push(Group {
            position: field.position,
            count,
            separator: vector.separator.map(|(_, id)| SymbolId(id)),
            trailing,
            children: start..node.children.len(),
            // Reconstructed nonempty groups contain elements directly.
            // Retain the optional helper only when absence was selected.
            symbol: if count == 0 {
                symbol
            } else {
                SymbolId(vector.repeat.entry)
            },
            field: field.name,
            element: vector.element,
            points: positions.point_range(bytes.clone()),
            bytes,
        });
    }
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
    root: &ParseNode,
    field: &GeneratedFieldOccurrence,
    vector: GeneratedVector,
    language: &LanguageMetadata,
) -> Option<(Vec<Step>, bool)> {
    let entry = vector.repeat.entry;
    let helper = vector.repeat.helper;
    let first = (field.target, Some(vector.element), Role::Element);
    let start = if let Some(optional) = field.optional
        && root.symbol_id.0 == optional.helper
    {
        (optional.helper, Some(field.name), Role::Optional)
    } else {
        (entry, Some(field.name), Role::Entry)
    };
    let mut pending = vec![(root, start)];
    let mut steps = Vec::new();
    let mut trailing = false;
    while let Some((node, (expected, tag, role))) = pending.pop() {
        if node.symbol_id.0 != expected || node.field_name.as_deref() != tag {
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
        let width = node
            .children
            .iter()
            .filter(|child| !extra(language, child))
            .count();
        let expected: &[_] = match (role, vector.separator, width) {
            (Role::Optional, _, 0) | (Role::Loop, Some(_), 0) => &[],
            (Role::Optional, _, 1) => &[(entry, None, Role::Entry)],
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
        for child in node.children.iter().rev() {
            let step = if extra(language, child) {
                (child.symbol_id.0, None, Role::Preserve)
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
    use crate::generated_schema::{GeneratedOwnerAlternative, GeneratedTransparentCarrier};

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
