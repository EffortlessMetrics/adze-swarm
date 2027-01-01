//! Execute the canonical optional-origin program over actual selected nodes.
//!
//! One admitted owner carries one program per prepared alternative. A node with
//! several alternatives is matched to exactly one of them by the selected
//! children's identities; a node matching none, or more than one, is reported
//! as `Incomplete` instead of borrowing another alternative's targets.
#[cfg(feature = "query")]
use super::AdzeEdge;
use super::{AdzeDocument, AdzeNode, NodeId, ParseOutcome};
use crate::generated_schema::GeneratedFieldProjectionV1;
use adze_tablegen::field_projection::{
    FieldOccurrence, OptionalCarrier, OwnerAlternative, OwnerProjection, RepeatCarrier,
    TransparentCarrier,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// A checked selected field path is unavailable or incomplete.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum FieldProjectionError {
    /// This entry point supplied facts only, or the selected owner is unsupported.
    #[error("canonical field projection unavailable for node {node:?}")]
    Unavailable {
        /// Selected document node.
        node: NodeId,
    },
    /// Selected structure or recovery facts cannot establish the declared path.
    #[error("canonical field projection incomplete for node {node:?}")]
    Incomplete {
        /// Selected document node.
        node: NodeId,
    },
    /// A concrete selected field target violates the canonical target set.
    #[error("wrong target {target:?} for field {field} on {node:?}")]
    WrongTarget {
        /// Field owner.
        node: NodeId,
        /// Canonical field name.
        field: String,
        /// Actual document-local offending target.
        target: NodeId,
        /// Actual grammar identity.
        actual: adze_ir::SymbolId,
    },
    /// A required field has no selected occurrence.
    #[error("missing required field {field} on {node:?}")]
    MissingRequired {
        /// Field owner.
        node: NodeId,
        /// Canonical field name.
        field: String,
    },
    /// A singular field has multiple actual selected occurrences.
    #[error("too many targets for field {field} on {node:?}")]
    TooMany {
        /// Field owner.
        node: NodeId,
        /// Canonical field name.
        field: String,
        /// Every actual occurrence, in source order.
        targets: Vec<NodeId>,
    },
}

/// What a document needs to project its fields, and the result once a query,
/// typed view or validation has asked for it. Parsing alone never does.
#[derive(Clone, Debug, Default)]
pub(super) struct Projection {
    plan: Option<ProjectionPlan>,
    index: OnceLock<ProjectionIndex>,
    #[cfg(feature = "query")]
    supertypes: OnceLock<super::supertypes::SupertypeIndex>,
}

#[derive(Clone, Debug)]
struct ProjectionPlan {
    owners: ProjectionOwners,
    source: FieldSource,
    incomplete_owners: BTreeSet<adze_ir::SymbolId>,
}

#[derive(Clone)]
enum ProjectionOwners {
    Generated(&'static GeneratedFieldProjectionV1),
    Prepared(Vec<OwnerProjection>),
}

// The generated program has no `Debug` of its own.
impl std::fmt::Debug for ProjectionOwners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (name, owners) = match self {
            Self::Generated(program) => ("Generated", program.owners.len()),
            Self::Prepared(owners) => ("Prepared", owners.len()),
        };
        f.debug_tuple(name).field(&owners).finish()
    }
}

#[derive(Clone, Debug, Default)]
struct ProjectionIndex {
    fields: BTreeMap<NodeId, Result<BTreeMap<String, Vec<NodeId>>, FieldProjectionError>>,
    // Store only substitutions the physical field-ID edges cannot express.
    // The target IDs themselves already live in fields above.
    #[cfg(feature = "query")]
    carriers: BTreeMap<NodeId, Box<[CarrierSlot]>>,
    // Recovery preserves observable direct edges. Only the logical fields
    // that require a verified transition must stay unavailable in queries.
    #[cfg(feature = "query")]
    recovered: BTreeMap<NodeId, RecoveryFields>,
    #[cfg(feature = "query")]
    positional: bool,
    // The generated parser labelled its own edges, from the build that also
    // made the program. They name the fields of a node even when no single
    // alternative explains its children, or when the text has an error.
    // Fields behind a helper that the tree shows are the exception, because
    // its edge can lack the label. They are listed by owner.
    #[cfg(feature = "query")]
    behind_shown_helpers: Option<BTreeMap<adze_ir::SymbolId, BTreeSet<String>>>,
}

#[cfg(feature = "query")]
#[derive(Clone, Debug)]
struct CarrierSlot {
    child: NodeId,
    name: String,
    occurrences: std::ops::Range<usize>,
}

/// The producer determines both field authority and the meaning of an
/// extra flag. In a complete analysis reduction every child consumes a
/// grammar slot, even if its display symbol is marked as an extra.
#[derive(Clone, Copy, Debug)]
enum FieldSource {
    /// Revision four and later retain alternative identities.
    GeneratedAlternatives,
    Generated {
        tagged: bool,
    },
    CompleteIr {
        tagged: bool,
    },
}

impl FieldSource {
    fn requires_tags(self) -> bool {
        match self {
            Self::GeneratedAlternatives => true,
            Self::Generated { tagged } | Self::CompleteIr { tagged } => tagged,
        }
    }
}

/// Fields requiring a transition are unavailable in recovery, except for
/// independently observed direct slots that happen to have the same name.
/// An admitted all-direct owner has an empty map. An explicitly incomplete
/// owner without a program has no entry at all.
#[cfg(feature = "query")]
type RecoveryFields = BTreeMap<String, BTreeSet<(adze_ir::SymbolId, NodeId)>>;

#[cfg(feature = "query")]
fn recovery_fields(
    record: AdzeNode<'_>,
    owner: &OwnerProjection,
    programs: &Programs<'_>,
    source: FieldSource,
) -> RecoveryFields {
    let direct_certified = source.requires_tags();
    let children = rhs_children(record, source);
    let selected = children
        .as_ref()
        .and_then(|children| alternative_for(owner, children, programs, source));
    let direct = |field: &FieldOccurrence| {
        field.optional.is_none() && field.repeat.is_none() && field.transparent.is_none()
    };
    let mut grants = RecoveryFields::new();
    // A checked query can request a carrier declared only on a sibling
    // alternative. Recovery cannot certify its absence or use a stray tag
    // in its place. Only the selected direct slots below can grant access.
    for field in owner.alternatives.iter().flat_map(|rule| &rule.fields) {
        // Legacy programs cannot certify all direct slots in bulk. Require
        // a matching physical tag at the selected position for each one.
        if !direct_certified || !direct(field) {
            grants.entry(field.name.clone()).or_default();
        }
    }
    if let (Some(rule), Some(children)) = (selected, children) {
        for field in &rule.fields {
            if direct(field)
                && let Some(allowed) = grants.get_mut(&field.name)
                && let Some(child) = children.get(field.position)
                && !child.is_error()
                && !child.is_missing()
                && child.grammar_id() == field.target
                && child.field_id().is_some()
                && child.field_name() == Some(field.name.as_str())
            {
                allowed.insert((field.target, child.node_id()));
            }
        }
    }
    grants
}

struct SelectedFields {
    targets: BTreeMap<String, Vec<NodeId>>,
    #[cfg(feature = "query")]
    carriers: Vec<CarrierSlot>,
}
/// Borrowed capability for a node whose selected fields and targets were checked.
///
/// This view references existing document-local NodeIds; it owns no syntax tree.
#[derive(Clone, Copy, Debug)]
pub struct FieldProjectionView<'doc> {
    document: &'doc AdzeDocument,
    id: NodeId,
}
impl<'doc> FieldProjectionView<'doc> {
    /// Return actual selected targets for a declared field of this checked view.
    ///
    /// Availability was established by `field_projection_view`, including all
    /// selected targets transitively. An undeclared field name yields no nodes;
    /// generated getters use only the names required by their checked cast.
    pub fn nodes(&self, field: &str) -> impl Iterator<Item = ProjectedTarget<'doc>> + 'doc {
        let document = self.document;
        document
            .projection_index()
            .and_then(|index| index.fields.get(&self.id))
            .and_then(|result| result.as_ref().ok())
            .and_then(|fields| fields.get(field))
            .into_iter()
            .flatten()
            .copied()
            .map(move |id| ProjectedTarget {
                view: Self { document, id },
            })
    }
}
/// An actual selected target yielded by a checked field projection.
#[derive(Clone, Copy, Debug)]
pub struct ProjectedTarget<'doc> {
    view: FieldProjectionView<'doc>,
}
impl<'doc> ProjectedTarget<'doc> {
    /// Existing native document-local identity.
    pub fn node_id(&self) -> NodeId {
        self.view.id
    }
    /// Original grammar identity, independent of visible aliases.
    pub fn grammar_id(&self) -> Option<adze_ir::SymbolId> {
        self.view
            .document
            .tree()
            .node(self.view.id)
            .map(|node| node.grammar_id())
    }
    /// Transitive capability checked by the originating view constructor.
    pub fn view(&self) -> FieldProjectionView<'doc> {
        self.view
    }
}
impl AdzeDocument {
    pub(crate) fn bind_field_projection(
        &mut self,
        program: Option<&'static GeneratedFieldProjectionV1>,
    ) {
        let Some(program) = program else {
            return;
        };
        // Generated programs omit unsupported nested owners, which therefore
        // stay Unavailable. Only complete IR can identify unadmitted repeats.
        let source = if program.projection_revision >= 4 {
            FieldSource::GeneratedAlternatives
        } else {
            FieldSource::Generated {
                tagged: program.projection_revision >= 2,
            }
        };
        self.bind_projection_plan(ProjectionPlan {
            owners: ProjectionOwners::Generated(program),
            source,
            incomplete_owners: BTreeSet::new(),
        });
    }

    fn generated_owners(program: &GeneratedFieldProjectionV1) -> Vec<OwnerProjection> {
        program
            .owners
            .iter()
            .map(|owner| OwnerProjection {
                owner: adze_ir::SymbolId(owner.owner),
                alternatives: owner
                    .alternatives
                    .iter()
                    .map(|alternative| OwnerAlternative {
                        rhs: alternative
                            .rhs
                            .iter()
                            .map(|id| adze_ir::SymbolId(*id))
                            .collect(),
                        fields: alternative
                            .fields
                            .iter()
                            .map(|field| FieldOccurrence {
                                name: field.name.to_owned(),
                                position: field.position,
                                target: adze_ir::SymbolId(field.target),
                                optional: field.optional.map(|optional| OptionalCarrier {
                                    helper: adze_ir::SymbolId(optional.helper),
                                    present_alternative: optional.present_alternative,
                                    empty_alternative: optional.empty_alternative,
                                }),
                                repeat: field.repeat.map(|repeat| RepeatCarrier {
                                    helper: adze_ir::SymbolId(repeat.helper),
                                    recursive_alternative: repeat.recursive_alternative,
                                    empty_alternative: repeat.empty_alternative,
                                }),
                                transparent: field.transparent.map(|transparent| {
                                    TransparentCarrier {
                                        helper: adze_ir::SymbolId(transparent.helper),
                                        position: transparent.position,
                                    }
                                }),
                            })
                            .collect(),
                    })
                    .collect(),
            })
            .collect()
    }

    pub(crate) fn bind_complete_ir_projection(
        &mut self,
        grammar: &adze_ir::Grammar,
        table: &adze_glr_core::ParseTable,
    ) {
        let owners = adze_tablegen::field_projection::for_grammar(grammar);
        let incomplete: BTreeSet<_> =
            adze_tablegen::field_projection::unadmitted_nested_repeat_owners(grammar)
                .into_iter()
                .collect();
        // An LR analysis table retains its prepared grammar but has no
        // physical field table at all. The matching IR's selected positions
        // can then certify direct children. Never bypass a partial field
        // table or borrow positions from a different grammar.
        let positional = !grammar.fields.is_empty()
            && table.field_names.is_empty()
            && table.field_map.is_empty()
            && table.grammar == *grammar;
        let source = FieldSource::CompleteIr {
            tagged: !positional,
        };
        self.bind_projection_plan(ProjectionPlan {
            owners: ProjectionOwners::Prepared(owners),
            source,
            incomplete_owners: incomplete,
        });
    }

    #[cfg(test)]
    fn bind_projection_owners(
        &mut self,
        owners: Vec<OwnerProjection>,
        source: FieldSource,
        incomplete_owners: &BTreeSet<adze_ir::SymbolId>,
    ) {
        self.bind_projection_plan(ProjectionPlan {
            owners: ProjectionOwners::Prepared(owners),
            source,
            incomplete_owners: incomplete_owners.clone(),
        });
    }

    fn bind_projection_plan(&mut self, plan: ProjectionPlan) {
        std::sync::Arc::make_mut(&mut self.snapshot).projection = Projection {
            plan: Some(plan),
            index: OnceLock::new(),
            #[cfg(feature = "query")]
            supertypes: OnceLock::new(),
        };
    }

    /// What the rules of a generated parser say about supertypes.
    #[cfg(feature = "query")]
    pub(super) fn supertype_index(&self) -> Option<&super::supertypes::SupertypeIndex> {
        let projection = &self.snapshot.projection;
        let ProjectionOwners::Generated(program) = &projection.plan.as_ref()?.owners else {
            return None;
        };
        let ids = |rhs: &[u16]| rhs.iter().map(|&id| adze_ir::SymbolId(id)).collect();
        let rules = program.owners.iter().map(|owner| {
            let rules = owner
                .alternatives
                .iter()
                .map(|rule| super::supertypes::Form {
                    parts: ids(rule.rhs),
                    fields: (rule.fields.iter())
                        .map(|field| (field.position, field.name))
                        .collect(),
                });
            (adze_ir::SymbolId(owner.owner), rules.collect())
        });
        let index = || super::supertypes::SupertypeIndex::new(self, rules);
        Some(projection.supertypes.get_or_init(index))
    }

    /// The projection of every node, or `None` for a facts-only document.
    fn projection_index(&self) -> Option<&ProjectionIndex> {
        let projection = &self.snapshot.projection;
        let plan = projection.plan.as_ref()?;
        Some(projection.index.get_or_init(|| self.project_all(plan)))
    }

    fn project_all(&self, plan: &ProjectionPlan) -> ProjectionIndex {
        let source = plan.source;
        let mut owners = match &plan.owners {
            ProjectionOwners::Generated(program) => Self::generated_owners(program),
            ProjectionOwners::Prepared(owners) => owners.clone(),
        };
        // Legacy descriptors may present valid slots out of order. Normalize
        // once for typed and query consumers. Stable ordering preserves the
        // declared inner positions of newer transparent helpers.
        for rule in owners.iter_mut().flat_map(|owner| &mut owner.alternatives) {
            rule.fields.sort_by_key(|field| field.position);
        }
        // A recovered document has no strict projection at any node. Decide
        // this once instead of rescanning for a surviving node per owner.
        let complete = self.outcome() == ParseOutcome::Complete;
        let programs = Programs::new(&owners, self, source);
        let mut index = ProjectionIndex {
            #[cfg(feature = "query")]
            positional: !source.requires_tags(),
            #[cfg(feature = "query")]
            behind_shown_helpers: matches!(source, FieldSource::GeneratedAlternatives)
                .then(|| self.behind_shown_helpers(&owners)),
            ..ProjectionIndex::default()
        };
        for node in self
            .syntax()
            .nodes
            .iter()
            .enumerate()
            .map(|(i, _)| NodeId::new(i))
        {
            let Some(record) = self.tree().node(node) else {
                continue;
            };
            if self
                .language()
                .field_semantics
                .get(&record.grammar_id())
                .is_none_or(BTreeMap::is_empty)
            {
                continue;
            }
            // Owners classified as unadmitted nested-composite repeats
            // fail closed as explicit Incomplete; every other owner with
            // no admitted program stays facts-only Unavailable (the
            // downstream transitive-target contract relies on that split).
            let result = programs
                .owners
                .get(&record.grammar_id())
                .ok_or_else(|| {
                    if plan.incomplete_owners.contains(&record.grammar_id()) {
                        FieldProjectionError::Incomplete { node }
                    } else {
                        FieldProjectionError::Unavailable { node }
                    }
                })
                .and_then(|owner| {
                    if !complete {
                        #[cfg(feature = "query")]
                        index
                            .recovered
                            .insert(node, recovery_fields(record, owner, &programs, source));
                        return Err(FieldProjectionError::Incomplete { node });
                    }
                    project_owner(self, node, owner, source, &programs)
                })
                .map(|projection| {
                    #[cfg(feature = "query")]
                    if !projection.carriers.is_empty() {
                        index
                            .carriers
                            .insert(node, projection.carriers.into_boxed_slice());
                    }
                    projection.targets
                });
            index.fields.insert(node, result);
        }
        index
    }

    /// The fields that each owner declares behind a helper that is not hidden.
    #[cfg(feature = "query")]
    fn behind_shown_helpers(
        &self,
        owners: &[OwnerProjection],
    ) -> BTreeMap<adze_ir::SymbolId, BTreeSet<String>> {
        let shown = |helper| {
            let kind = self.language().symbol(helper);
            kind.is_none_or(|kind| kind.is_visible())
        };
        let mut found = BTreeMap::<_, BTreeSet<_>>::new();
        for owner in owners {
            for (rule, field) in owner
                .alternatives
                .iter()
                .flat_map(|rule| rule.fields.iter().map(move |field| (rule, field)))
            {
                let slot = rule.rhs.get(field.position).copied();
                let helpers = [
                    slot.filter(|slot| *slot != field.target),
                    field.optional.as_ref().map(|carrier| carrier.helper),
                    field.repeat.as_ref().map(|carrier| carrier.helper),
                    field.transparent.as_ref().map(|carrier| carrier.helper),
                ];
                // The tree shows the node around a generated list, which the
                // program does not name behind an optional helper.
                let list = field.repeat.is_some() && field.transparent.is_some();
                if list || helpers.into_iter().flatten().any(shown) {
                    let fields = found.entry(owner.owner).or_default();
                    fields.insert(field.name.clone());
                }
            }
        }
        found
    }

    /// Substitute just the requested fields in a checked sibling pattern.
    /// Each request is one place in the pattern with its alternatives: a field,
    /// or `None` for no field, and the kind it accepts, or `None` for any.
    /// One usable alternative is enough.
    /// Facts-only documents keep their physical field semantics, and so do the
    /// nodes of a generated parser without a projection. Elsewhere a failed
    /// projection is distinct from an absent field, even for ? or *.
    #[cfg(feature = "query")]
    pub(crate) fn query_field_children<'a, V>(
        &'a self,
        owner: NodeId,
        fields_requested: &[Vec<(Option<&str>, Option<adze_ir::SymbolId>)>],
        mut view: impl FnMut(NodeId, Option<&'a str>) -> V,
    ) -> Result<Option<Vec<V>>, ()> {
        let Some(projection) = self.projection_index() else {
            return Ok(None);
        };
        let requested = |name: &str| {
            let mut choices = fields_requested.iter().flatten();
            choices.any(|(field, _)| *field == Some(name))
        };
        let labelled = projection
            .behind_shown_helpers
            .as_ref()
            .is_some_and(|owners| {
                let kind = self.tree().node(owner).map(|node| node.grammar_id());
                let fields = kind.and_then(|kind| owners.get(&kind));
                !fields.is_some_and(|fields| fields.iter().any(|field| requested(field)))
            });
        if let Some(grants) = projection.recovered.get(&owner)
            && !labelled
        {
            let mut mixed = false;
            for choices in fields_requested {
                let mut usable = false;
                for (name, target) in choices {
                    let Some(allowed) = name.and_then(|name| grants.get(name)) else {
                        usable = true;
                        continue;
                    };
                    mixed = true;
                    usable |= allowed.iter().any(|(symbol, _)| {
                        target.is_none_or(|kind| self.language().is_subtype_of(*symbol, kind))
                    });
                }
                if !usable {
                    return Err(());
                }
            }
            if !mixed {
                return Ok(None);
            }
            let mut sequence = Vec::new();
            for edge in self.tree().node(owner).ok_or(())?.child_edges() {
                let child = edge.child().ok_or(())?;
                let name = edge
                    .field_id()
                    .and_then(|id| self.language().field_name_for_id(id.get()))
                    .filter(|name| {
                        grants.get(*name).is_none_or(|allowed| {
                            allowed.contains(&(child.grammar_id(), child.node_id()))
                        })
                    });
                sequence.push(view(child.node_id(), name));
            }
            return Ok(Some(sequence));
        }
        let fields = match projection.fields.get(&owner) {
            None | Some(Err(FieldProjectionError::Unavailable { .. })) => return Ok(None),
            Some(Err(_)) if labelled => return Ok(None),
            Some(Err(_)) => return Err(()),
            Some(Ok(fields)) => fields,
        };
        // A positional alternative can omit every requested field. Its
        // physical siblings still participate in the match, but none of
        // their incidental labels can bind an absent slot.
        let slots = projection
            .carriers
            .get(&owner)
            .map(Box::as_ref)
            .unwrap_or_default();
        if !projection.positional && !slots.iter().any(|slot| requested(&slot.name)) {
            return Ok(None);
        }
        let mut sequence = Vec::new();
        for edge in self.tree().node(owner).ok_or(())?.child_edges() {
            let child = edge.child().ok_or(())?.node_id();
            // Several distinct inner positions can share one transparent
            // helper. Preserve their certified order and consume the helper
            // once, including when every requested occurrence is absent.
            let first = slots.partition_point(|slot| slot.child < child);
            let mut replaced = false;
            let mut targets = Vec::new();
            for slot in slots
                .get(first..)
                .ok_or(())?
                .iter()
                .take_while(|slot| slot.child == child)
                .filter(|slot| requested(&slot.name))
            {
                replaced = true;
                let (name, all) = fields.get_key_value(&slot.name).ok_or(())?;
                let occurrences = all.get(slot.occurrences.clone()).ok_or(())?;
                targets.extend(occurrences.iter().map(|&id| (id, name.as_str())));
            }
            if replaced {
                match self.hidden_siblings(edge, &targets, projection.positional) {
                    Some(nodes) => {
                        sequence.extend(nodes.into_iter().map(|(id, name)| view(id, name)));
                    }
                    None => {
                        sequence.extend(targets.iter().map(|&(id, name)| view(id, Some(name))));
                    }
                }
            }
            if !replaced {
                // Revision 1 establishes positions without certifying any
                // physical tags. A stale tag on a different child must not
                // resurrect a verified empty field.
                let physical = if projection.positional {
                    None
                } else {
                    edge.field_name()
                };
                sequence.push(view(child, physical));
            }
        }
        Ok(Some(sequence))
    }

    /// The nodes that stand in the place of a hidden helper, with the verified
    /// `targets` under their fields. The helper can also hold parts that no
    /// requested field covers, such as an operator between two operands.
    /// `None` when `helper` is not hidden or a target lies elsewhere.
    #[cfg(feature = "query")]
    fn hidden_siblings<'a>(
        &'a self,
        helper: AdzeEdge<'a>,
        targets: &[(NodeId, &'a str)],
        positional: bool,
    ) -> Option<Vec<(NodeId, Option<&'a str>)>> {
        let label = |edge: &AdzeEdge<'a>| edge.field_name().filter(|_| !positional);
        let root = helper.child()?;
        // Another carrier, such as that of an absent optional field, has no
        // parts to show beside the targets.
        if !self.language().hides(root.record()) {
            return None;
        }
        let mut nodes = Vec::new();
        let mut found = 0;
        let mut pending = vec![(root, label(&helper))];
        while let Some((node, outer)) = pending.pop() {
            let target = targets.iter().find(|(id, _)| *id == node.node_id());
            if let Some((id, name)) = target {
                found += 1;
                nodes.push((*id, Some(*name)));
            } else if self.language().hides(node.record()) {
                let first = pending.len();
                for edge in node.child_edges() {
                    let child = edge.child()?;
                    let outer = outer.filter(|_| !child.is_extra());
                    pending.push((child, label(&edge).or(outer)));
                }
                pending.get_mut(first..)?.reverse();
            } else {
                nodes.push((node.node_id(), outer));
            }
        }
        (found == targets.len()).then_some(nodes)
    }

    /// Strictly validate fields on one owner using the producer's shared projection.
    ///
    /// This is node-scoped: target nodes retain their own separate validation
    /// obligation. Legacy `validate_fields` continues grant-only validation.
    pub fn validate_fields_strict_at(&self, node: NodeId) -> Result<(), FieldProjectionError> {
        self.projection_index()
            .ok_or(FieldProjectionError::Unavailable { node })?
            .fields
            .get(&node)
            .ok_or(FieldProjectionError::Unavailable { node })?
            .as_ref()
            .map(|_| ())
            .map_err(Clone::clone)
    }

    /// Obtain a checked logical field view for a selected node.
    ///
    /// Validate this owner and its selected targets transitively. Legacy fact-only
    /// documents cannot grant field capability. Nodes with no declared fields may
    /// still cast without unrelated projection support.
    pub fn field_projection_view(
        &self,
        id: NodeId,
        required_fields: &[&str],
    ) -> Result<FieldProjectionView<'_>, FieldProjectionError> {
        check_node(self, id, required_fields)?;
        Ok(FieldProjectionView { document: self, id })
    }
}
fn check_node(
    document: &AdzeDocument,
    root: NodeId,
    required: &[&str],
) -> Result<(), FieldProjectionError> {
    // Selected syntax may be deeply nested. Validate transitively without a
    // recursive Rust call stack, and distinguish a shared target from a cycle.
    let mut pending = vec![(root, false)];
    let mut active = BTreeSet::new();
    let mut complete = BTreeSet::new();
    while let Some((id, exiting)) = pending.pop() {
        if exiting {
            active.remove(&id);
            complete.insert(id);
            continue;
        }
        if complete.contains(&id) {
            continue;
        }
        if !active.insert(id) {
            return Err(FieldProjectionError::Incomplete { node: id });
        }
        let node = document
            .tree()
            .node(id)
            .ok_or(FieldProjectionError::Incomplete { node: id })?;
        let facts = document.language().field_semantics.get(&node.grammar_id());
        let required = if id == root { required } else { &[] };
        if required.is_empty() && facts.is_none_or(BTreeMap::is_empty) {
            active.remove(&id);
            complete.insert(id);
            continue;
        }
        let fields = document
            .projection_index()
            .ok_or(FieldProjectionError::Unavailable { node: id })?
            .fields
            .get(&id)
            .ok_or(FieldProjectionError::Unavailable { node: id })?
            .as_ref()
            .map_err(Clone::clone)?;
        if !required.iter().all(|name| fields.contains_key(*name)) {
            return Err(FieldProjectionError::Incomplete { node: id });
        }
        pending.push((id, true));
        pending.extend(
            fields
                .values()
                .flatten()
                .rev()
                .map(|target| (*target, false)),
        );
    }
    Ok(())
}

struct Programs<'a> {
    language: &'a super::LanguageMetadata,
    owners: BTreeMap<adze_ir::SymbolId, &'a OwnerProjection>,
    // Empty sets represent a declared but unproved transition.
    hidden: BTreeMap<adze_ir::SymbolId, BTreeSet<adze_ir::SymbolId>>,
    // Admitted one-slot nested declarations retain the physical field.
    nominal: BTreeMap<adze_ir::SymbolId, BTreeSet<adze_ir::SymbolId>>,
}

impl<'a> Programs<'a> {
    fn new(owners: &'a [OwnerProjection], document: &'a AdzeDocument, source: FieldSource) -> Self {
        let mut programs = Self {
            language: document.language(),
            owners: owners.iter().map(|owner| (owner.owner, owner)).collect(),
            hidden: BTreeMap::new(),
            nominal: BTreeMap::new(),
        };
        if matches!(source, FieldSource::Generated { .. })
            || document.outcome() != ParseOutcome::Complete
        {
            return programs;
        }
        let language = document.language();
        for kind in language
            .symbols()
            .iter()
            .filter(|kind| kind.is_supertype() && !kind.is_visible())
        {
            let id = kind.symbol_id();
            let Some(owner) = programs.owners.get(&id) else {
                programs.hidden.entry(id).or_default();
                continue;
            };
            // Widths and field bindings are independently checked on
            // descriptor admission. Preserve a compound or fielded node.
            if owner
                .alternatives
                .iter()
                .any(|rule| rule.rhs.len() != 1 || !rule.fields.is_empty())
            {
                continue;
            }
            let targets: BTreeSet<_> = language.subtypes(id).iter().copied().collect();
            let children: BTreeSet<_> = owner
                .alternatives
                .iter()
                .flat_map(|rule| rule.rhs.iter().copied())
                .collect();
            let direct = children.iter().all(|child| {
                language
                    .symbol(*child)
                    .is_some_and(|kind| kind.is_visible() && !kind.is_supertype())
            });
            // LR elides a hidden unary production. Streaming GLR keeps
            // its node. Only a complete direct declaration can substitute.
            if direct && owner.alternatives.len() == children.len() && children == targets {
                programs.hidden.insert(id, children);
            } else if programs.nested_agrees(language, id, &children, &targets) {
                programs.nominal.insert(id, children);
            } else {
                programs.hidden.entry(id).or_default();
            }
        }
        programs
    }

    /// Check declarations, never search a selected tree for a matching
    /// descendant. Visit each helper once, including shared productions.
    fn nested_agrees(
        &self,
        language: &super::LanguageMetadata,
        owner: adze_ir::SymbolId,
        children: &BTreeSet<adze_ir::SymbolId>,
        targets: &BTreeSet<adze_ir::SymbolId>,
    ) -> bool {
        let mut leaves = BTreeSet::new();
        let mut pending: Vec<_> = children.iter().map(|&id| (owner, id)).collect();
        let mut visited = BTreeSet::new();
        let mut opaque = false;
        while let Some((parent, id)) = pending.pop() {
            if !visited.insert(id) {
                continue;
            }
            let Some(kind) = language.symbol(id) else {
                return false;
            };
            if kind.is_supertype() {
                if id == owner {
                    return false;
                }
                leaves.insert(id);
                leaves.extend(
                    language
                        .subtypes(id)
                        .iter()
                        .copied()
                        .filter(|target| *target != owner),
                );
            } else if kind.is_terminal() || (kind.is_visible() && targets.contains(&id)) {
                leaves.insert(id);
            } else if let Some(helper) = self.owners.get(&id) {
                // Normalization can give an internal helper a visible ABI name.
                // Only look through that owner when its parent does not
                // declare it as a concrete child in the source schema.
                if kind.is_visible()
                    && language
                        .child_semantics(parent)
                        .is_some_and(|facts| facts.target_kinds.contains(&id))
                {
                    return false;
                }
                for rule in &helper.alternatives {
                    let fielded: BTreeSet<_> =
                        rule.fields.iter().map(|field| field.position).collect();
                    pending.extend(rule.rhs.iter().enumerate().filter_map(|(index, child)| {
                        (!fielded.contains(&index)).then_some((id, *child))
                    }));
                }
            } else if !self.owners.contains_key(&id) && language.child_semantics(id).is_none() {
                // A normalized optional can be deliberately absent from
                // projection owners. Its containing rule still supplies
                // canonical named children. Preserve the existing nominal
                // edge without granting any concrete substitution.
                opaque = true;
                if let Some(facts) = language.child_semantics(parent) {
                    leaves.extend(facts.target_kinds.iter().copied());
                }
            } else {
                return false;
            }
        }
        leaves == *targets
            || (opaque
                && leaves.is_subset(targets)
                && targets.difference(&leaves).all(|id| {
                    language
                        .symbol(*id)
                        .is_some_and(|kind| kind.is_terminal() && !kind.is_named())
                }))
    }

    /// Whether `actual` can stand for a declared field target. The target can
    /// be a hidden rule whose only child the native parser left in its place.
    /// A supertype follows its declared subtypes alone, because typed handles
    /// promise one of them.
    fn holds(&self, target: adze_ir::SymbolId, actual: adze_ir::SymbolId) -> bool {
        self.matches(target, actual)
            || (self
                .language
                .symbol(target)
                .is_some_and(|kind| !kind.is_supertype())
                && self.elides(target, actual))
    }

    /// See [`hidden_unary_holds`].
    fn elides(&self, helper: adze_ir::SymbolId, actual: adze_ir::SymbolId) -> bool {
        hidden_unary_holds(self.language, helper, actual, |id| {
            let rules = self.owners.get(&id).map(|owner| &owner.alternatives);
            rules
                .into_iter()
                .flatten()
                .filter_map(|rule| match rule.rhs.as_slice() {
                    [symbol] if rule.fields.is_empty() => Some(*symbol),
                    _ => None,
                })
        })
    }

    fn matches(&self, expected: adze_ir::SymbolId, actual: adze_ir::SymbolId) -> bool {
        expected == actual
            || self
                .hidden
                .get(&expected)
                .is_some_and(|allowed| allowed.contains(&actual))
    }
}

fn single_rule<'a>(
    programs: &Programs<'a>,
    helper: adze_ir::SymbolId,
) -> Option<&'a OwnerAlternative> {
    let [rule] = programs.owners.get(&helper)?.alternatives.as_slice() else {
        return None;
    };
    Some(rule)
}

/// Generated trees may interleave extras. An LR analysis reduction instead
/// pops exactly the selected RHS width. Removing a child based on its alias
/// or display flags could falsely select a shorter sibling alternative.
fn rhs_children<'doc>(node: AdzeNode<'doc>, source: FieldSource) -> Option<Vec<AdzeNode<'doc>>> {
    node.child_edges()
        .map(|edge| edge.child())
        .filter(|child| {
            matches!(source, FieldSource::CompleteIr { .. })
                || child.is_none_or(|node| !node.is_extra())
        })
        .collect()
}

/// Match the complete set of observed FIELD edges, including their positions.
/// An occurrence allowed only by a sibling alternative cannot be borrowed here.
fn direct_bindings_match(
    rule: &OwnerAlternative,
    children: &[AdzeNode<'_>],
    programs: &Programs<'_>,
) -> bool {
    let count = children
        .iter()
        .filter(|child| child.field_name().is_some())
        .count();
    count == rule.fields.len()
        && rule.fields.iter().all(|field| {
            children.get(field.position).is_some_and(|child| {
                child.field_name() == Some(field.name.as_str())
                    && programs.holds(field.target, child.grammar_id())
            })
        })
}

/// Whether one prepared alternative describes these selected children.
///
/// Match each position against the recorded alternative. A hidden supertype
/// can be replaced by its proven concrete child, including inside the
/// single explicitly recorded transparent wrapper. With `elided`, a slot without
/// a field also accepts the only symbol inside its hidden helper.
fn alternative_matches(
    alternative: &OwnerAlternative,
    children: &[AdzeNode<'_>],
    programs: &Programs<'_>,
    elided: bool,
) -> bool {
    alternative.rhs.len() == children.len()
        && alternative
            .rhs
            .iter()
            .zip(children)
            .enumerate()
            .all(|(position, (expected, child))| {
                programs.matches(*expected, child.grammar_id())
                    || alternative.fields.iter().any(|field| {
                        field.position == position
                            && programs.holds(field.target, child.grammar_id())
                            && (field.target == *expected
                                || field
                                    .optional
                                    .as_ref()
                                    .is_some_and(|optional| optional.helper == *expected)
                                || field.transparent.as_ref().is_some_and(|transparent| {
                                    transparent.helper == *expected
                                        && transparent.position == 0
                                        && single_rule(programs, *expected)
                                            .is_some_and(|rule| rule.rhs == [field.target])
                                }))
                    })
                    || (elided
                        && alternative
                            .fields
                            .iter()
                            .all(|field| field.position != position)
                        && programs.elides(*expected, child.grammar_id()))
            })
}

/// Whether the native parser can leave `actual` in place of `helper`.
///
/// It drops the node of a hidden rule that has a single child, for example
/// that of a list with one element. Follow only declared alternatives with one
/// symbol and no field, through any number of hidden rules.
pub(super) fn hidden_unary_holds<I: IntoIterator<Item = adze_ir::SymbolId>>(
    language: &super::LanguageMetadata,
    helper: adze_ir::SymbolId,
    actual: adze_ir::SymbolId,
    single_symbols: impl Fn(adze_ir::SymbolId) -> I,
) -> bool {
    let mut seen = BTreeSet::new();
    let mut pending = vec![helper];
    while let Some(id) = pending.pop() {
        let hidden = language.symbol(id).is_some_and(|kind| !kind.is_visible());
        if !hidden || !seen.insert(id) {
            continue;
        }
        for symbol in single_symbols(id) {
            if symbol == actual {
                return true;
            }
            pending.push(symbol);
        }
    }
    false
}

/// Select the single alternative matching the selected children.
///
/// Zero or several matches are incomplete: a projection that cannot name one
/// alternative for this node never falls back to another alternative's targets.
fn alternative_for<'projection, 'doc>(
    owner: &'projection OwnerProjection,
    children: &[AdzeNode<'doc>],
    programs: &Programs<'_>,
    source: FieldSource,
) -> Option<&'projection OwnerAlternative> {
    // An alternative that names these exact children wins over one that only
    // reaches them through an omitted hidden helper.
    let elided = !owner
        .alternatives
        .iter()
        .any(|rule| alternative_matches(rule, children, programs, false));
    let mut matching = owner
        .alternatives
        .iter()
        .filter(|rule| alternative_matches(rule, children, programs, elided));
    let first = matching.next()?;
    // Alternatives that differ only in an alias have the same fields.
    let mut matching = matching.filter(|rule| *rule != first);
    let Some(second) = matching.next() else {
        return Some(first);
    };
    // A concrete child can also match a declared, elided supertype.
    // Discard only alternatives contradicted by certified physical labels.
    // Carriers may have no outer label. A surviving program still has to
    // pass all ordinary per-slot and carrier checks in project_owner.
    if !source.requires_tags()
        || programs.hidden.is_empty()
        || children.iter().all(|child| child.field_name().is_none())
    {
        return None;
    }
    let mut expanded = false;
    let mut selected = None;
    for rule in [first, second].into_iter().chain(matching) {
        expanded |= rule
            .rhs
            .iter()
            .zip(children)
            .enumerate()
            .any(|(position, (id, child))| {
                let actual = child.grammar_id();
                let substituted = |id: &adze_ir::SymbolId| {
                    programs
                        .hidden
                        .get(id)
                        .is_some_and(|allowed| allowed.contains(&actual))
                };
                substituted(id)
                    || rule
                        .fields
                        .iter()
                        .any(|field| field.position == position && substituted(&field.target))
            });
        let consistent = children.iter().enumerate().all(|(position, child)| {
            let mut here = rule
                .fields
                .iter()
                .filter(|field| field.position == position);
            if let Some(label) = child.field_name() {
                here.any(|field| field.name == label)
            } else {
                here.all(|field| {
                    field.optional.is_some()
                        || field.repeat.is_some()
                        || field.transparent.is_some()
                })
            }
        });
        if consistent && selected.replace(rule).is_some() {
            return None;
        }
    }
    if expanded { selected } else { None }
}

fn project_owner(
    document: &AdzeDocument,
    id: NodeId,
    owner: &OwnerProjection,
    source: FieldSource,
    programs: &Programs<'_>,
) -> Result<SelectedFields, FieldProjectionError> {
    let direct_certified = source.requires_tags();
    let incomplete = || FieldProjectionError::Incomplete { node: id };
    let node = document.tree().node(id).ok_or_else(incomplete)?;
    let children = rhs_children(node, source).ok_or_else(incomplete)?;
    // The owner's alternatives are identity-bearing: with several prepared
    // alternatives exactly one may describe these children. A single
    // alternative keeps the historical positional-and-semantic order, so the
    // owner's own fact violations keep their precise error kinds.
    let expanded;
    let alternative = if let Some(selection) = document.syntax().vectors.get(&id) {
        expanded = selection
            .as_ref()
            .and_then(|selection| selection.expand(&owner.alternatives))
            .ok_or_else(incomplete)?;
        &expanded
    } else if owner
        .alternatives
        .iter()
        .flat_map(|rule| &rule.fields)
        .any(|field| field.repeat.is_some() && field.transparent.is_some())
    {
        return Err(incomplete());
    } else if owner.alternatives.len() == 1 {
        &owner.alternatives[0]
    } else {
        alternative_for(owner, &children, programs, source).ok_or_else(incomplete)?
    };
    // A declared field omitted by this alternative is empty. Use the complete
    // admitted program for the keys so a facts-only field still fails closed.
    let mut fields: BTreeMap<String, Vec<NodeId>> = owner
        .alternatives
        .iter()
        .flat_map(|alternative| &alternative.fields)
        .map(|field| (field.name.clone(), Vec::new()))
        .collect();
    #[cfg(feature = "query")]
    let mut carriers = Vec::new();
    if direct_certified
        && alternative.fields.iter().all(|field| {
            field.optional.is_none()
                && field.repeat.is_none()
                && field.transparent.is_none()
                && !programs.hidden.contains_key(&field.target)
        })
    {
        // Observe actual FIELD edges first to preserve WrongTarget,
        // MissingRequired and TooMany diagnostics, even on malformed trees.
        for child in &children {
            if child.is_error() || child.is_missing() {
                return Err(incomplete());
            }
            if let Some(name) = child.field_name() {
                let targets = fields.get_mut(name).ok_or_else(incomplete)?;
                #[cfg(feature = "query")]
                if child.field_id().is_none() {
                    carriers.push(CarrierSlot {
                        child: child.node_id(),
                        name: name.to_owned(),
                        occurrences: targets.len()..targets.len() + 1,
                    });
                }
                targets.push(child.node_id());
            }
        }
        validate_observed_fields(document, id, &fields, programs, source)?;
        if !alternative_matches(alternative, &children, programs, true)
            || !direct_bindings_match(alternative, &children, programs)
        {
            return Err(incomplete());
        }
        #[cfg(feature = "query")]
        carriers.sort_by_key(|slot| slot.child);
        return Ok(SelectedFields {
            targets: fields,
            #[cfg(feature = "query")]
            carriers,
        });
    }
    if !alternative_matches(alternative, &children, programs, true) {
        return Err(incomplete());
    }
    // Optional and repeat occurrences can be represented by an untagged
    // carrier. Any tag that *is* present must belong to this exact slot.
    // A carrier never relaxes the direct FIELD checks on its siblings.
    for (position, child) in children.iter().enumerate() {
        if child.is_error() || child.is_missing() {
            return Err(incomplete());
        }
        if direct_certified
            && let Some(name) = child.field_name()
            && !alternative
                .fields
                .iter()
                .any(|field| field.position == position && field.name == name)
        {
            return Err(incomplete());
        }
    }
    for field in &alternative.fields {
        let targets = fields.get_mut(&field.name).ok_or_else(incomplete)?;
        let selected = children.get(field.position).ok_or_else(incomplete)?;
        let first = targets.len();
        if let Some(repeat) = field.repeat.as_ref() {
            // Zero occurrences is the empty carrier alone: it contributes no
            // target and no Empty/None occurrence. Otherwise walk only the
            // producer-declared recursive chain; the item child is opaque.
            // A `OneOrMore` base carrier holds exactly one item and emits
            // it; zero targets stay impossible for that kind.
            //
            // The owner's prepared slot names the producer-declared entry
            // helper. Left-recursion elimination can split that entry from the
            // self-recursive loop helper, so the selected node may carry the
            // entry identity while every inner carrier node carries the loop
            // identity. Both are producer-certified; anything else is
            // incomplete.
            let entry = alternative.rhs.get(field.position).map(|symbol| symbol.0);
            let selected_id = selected.grammar_id().0;
            if selected_id != repeat.helper.0 && Some(selected_id) != entry {
                return Err(incomplete());
            }
            enum Work {
                Visit(NodeId),
                Emit(NodeId),
            }
            let mut work = vec![Work::Visit(selected.node_id())];
            let mut seen = std::collections::BTreeSet::new();
            while let Some(step) = work.pop() {
                let current = match step {
                    Work::Emit(target) => {
                        targets.push(target);
                        continue;
                    }
                    Work::Visit(current) => current,
                };
                if !seen.insert(current) {
                    return Err(incomplete());
                }
                let carrier = document.tree().node(current).ok_or_else(incomplete)?;
                if carrier.is_error() || carrier.is_missing() {
                    return Err(incomplete());
                }
                // Only the selected node may carry the entry identity; the
                // recursive chain below it must be the loop helper.
                let is_entry =
                    current == selected.node_id() && Some(carrier.grammar_id().0) == entry;
                if carrier.grammar_id() != repeat.helper && !is_entry {
                    return Err(incomplete());
                }
                let carrier_children = rhs_children(carrier, source).ok_or_else(incomplete)?;
                if carrier_children
                    .iter()
                    .any(|child| child.is_error() || child.is_missing())
                {
                    return Err(incomplete());
                }
                match carrier_children.as_slice() {
                    [] => {}
                    // Left-recursion-transformed loop: `loop -> item loop`.
                    [item, tail]
                        if tail.grammar_id() == repeat.helper
                            && programs.holds(field.target, item.grammar_id()) =>
                    {
                        work.push(Work::Visit(tail.node_id()));
                        work.push(Work::Emit(item.node_id()));
                    }
                    // Untransformed loop: `helper -> helper item`.
                    [inner, item]
                        if inner.grammar_id() == repeat.helper
                            && programs.holds(field.target, item.grammar_id()) =>
                    {
                        work.push(Work::Emit(item.node_id()));
                        work.push(Work::Visit(inner.node_id()));
                    }
                    // Pure entry wrapper before the unit rule is inlined:
                    // `entry -> loop`.
                    [inner] if is_entry && inner.grammar_id() == repeat.helper => {
                        work.push(Work::Visit(inner.node_id()));
                    }
                    // `OneOrMore` base: a single item with no empty
                    // occurrence. `ZeroOrMore` carriers only produce empty
                    // or recursive nodes from their admitted alternatives.
                    [item] if programs.holds(field.target, item.grammar_id()) => {
                        targets.push(item.node_id());
                    }
                    _ => return Err(incomplete()),
                }
            }
        } else if let Some(optional) = field.optional.as_ref() {
            if selected.grammar_id() == optional.helper {
                let selected_children = rhs_children(*selected, source).ok_or_else(incomplete)?;
                match selected_children.as_slice() {
                    [] => {}
                    [child] if programs.holds(field.target, child.grammar_id()) => {
                        targets.push(child.node_id())
                    }
                    _ => return Err(incomplete()),
                }
            } else if programs.holds(field.target, selected.grammar_id()) {
                targets.push(selected.node_id());
            } else {
                return Err(incomplete());
            }
        } else if let Some(transparent) = field.transparent.as_ref() {
            let helper = single_rule(programs, transparent.helper).ok_or_else(incomplete)?;
            let name = Some(field.name.as_str());
            if selected.grammar_id() == transparent.helper {
                let wrapper_children = rhs_children(*selected, source).ok_or_else(incomplete)?;
                if wrapper_children.len() != helper.rhs.len()
                    || (direct_certified
                        && !direct_bindings_match(helper, &wrapper_children, programs))
                    || wrapper_children
                        .iter()
                        .zip(&helper.rhs)
                        .any(|(child, expected)| {
                            !programs.holds(*expected, child.grammar_id())
                                || child.is_error()
                                || child.is_missing()
                        })
                {
                    return Err(incomplete());
                }
                let inner = wrapper_children
                    .get(transparent.position)
                    .ok_or_else(incomplete)?;
                // For an outer binding the edge leads to the unfielded
                // wrapper. A hoisted binding belongs to the inner edge.
                // Equal token kinds in another slot do not certify either.
                let binding_matches = if !direct_certified {
                    // A positional program proves the exact wrapper and
                    // inner slot without requiring a physical label.
                    selected.field_name().is_none() && inner.field_name().is_none()
                } else if helper.fields.is_empty() {
                    selected.field_name() == name && inner.field_name().is_none()
                } else {
                    selected.field_name().is_none() && inner.field_name() == name
                };
                if !binding_matches || !programs.holds(field.target, inner.grammar_id()) {
                    return Err(incomplete());
                }
                targets.push(inner.node_id());
            } else if programs.holds(field.target, selected.grammar_id())
                && selected.field_name() == direct_certified.then_some(field.name.as_str())
            {
                targets.push(selected.node_id());
            } else {
                return Err(incomplete());
            }
        } else if programs.holds(field.target, selected.grammar_id())
            && (!direct_certified || selected.field_name() == Some(field.name.as_str()))
        {
            targets.push(selected.node_id());
        } else {
            return Err(incomplete());
        }
        if let Some(allowed) = programs.hidden.get(&field.target) {
            for id in targets.iter_mut().skip(first) {
                let target = document.tree().node(*id).ok_or_else(incomplete)?;
                if target.record().alias_symbol_id().is_some() {
                    // The tree shows this rule under the name of its alias.
                } else if target.grammar_id() == field.target {
                    let children = rhs_children(target, source).ok_or_else(incomplete)?;
                    let [concrete] = children.as_slice() else {
                        return Err(incomplete());
                    };
                    if concrete.is_error()
                        || concrete.is_missing()
                        || concrete.field_name().is_some()
                        || !allowed.contains(&concrete.grammar_id())
                    {
                        return Err(incomplete());
                    }
                    *id = concrete.node_id();
                } else if !allowed.contains(&target.grammar_id()) {
                    return Err(incomplete());
                }
            }
        }
        #[cfg(feature = "query")]
        if !direct_certified
            || programs.hidden.contains_key(&field.target)
            || field.repeat.is_some()
            || field.optional.is_some()
            || field.transparent.is_some()
            || selected.field_id().is_none()
        {
            carriers.push(CarrierSlot {
                child: selected.node_id(),
                name: field.name.clone(),
                occurrences: first..targets.len(),
            });
        }
    }
    validate_observed_fields(document, id, &fields, programs, source)?;
    #[cfg(feature = "query")]
    // Preserve inner slot order for a shared hidden helper.
    carriers.sort_by_key(|slot| slot.child);
    Ok(SelectedFields {
        targets: fields,
        #[cfg(feature = "query")]
        carriers,
    })
}

fn validate_observed_fields(
    document: &AdzeDocument,
    node: NodeId,
    fields: &BTreeMap<String, Vec<NodeId>>,
    programs: &Programs<'_>,
    source: FieldSource,
) -> Result<(), FieldProjectionError> {
    let owner = document
        .tree()
        .node(node)
        .ok_or(FieldProjectionError::Incomplete { node })?;
    let facts = document
        .language()
        .field_semantics
        .get(&owner.grammar_id())
        .ok_or(FieldProjectionError::Unavailable { node })?;
    for (name, fact) in facts {
        // Verify the declared field even when this alternative omits it
        // or an empty optional/repeat carrier contributes no occurrences.
        if fact
            .target_kinds
            .iter()
            .any(|kind| programs.hidden.get(kind).is_some_and(BTreeSet::is_empty))
        {
            return Err(FieldProjectionError::Incomplete { node });
        }
        let targets = fields
            .get(name)
            .ok_or(FieldProjectionError::Incomplete { node })?;
        for target in targets {
            let selected = document
                .tree()
                .node(*target)
                .ok_or(FieldProjectionError::Incomplete { node })?;
            let actual = selected.grammar_id();
            if let Some(allowed) = programs.nominal.get(&actual) {
                let children = rhs_children(selected, source)
                    .ok_or(FieldProjectionError::Incomplete { node })?;
                if !matches!(children.as_slice(), [child] if allowed.contains(&child.grammar_id()))
                {
                    return Err(FieldProjectionError::Incomplete { node });
                }
            }
            if !fact
                .target_kinds
                .iter()
                .any(|target| programs.holds(*target, actual))
            {
                return Err(FieldProjectionError::WrongTarget {
                    node,
                    field: name.clone(),
                    target: *target,
                    actual,
                });
            }
        }
        if fact.required && targets.is_empty() {
            return Err(FieldProjectionError::MissingRequired {
                node,
                field: name.clone(),
            });
        }
        if !fact.multiple && targets.len() > 1 {
            return Err(FieldProjectionError::TooMany {
                node,
                field: name.clone(),
                targets: targets.clone(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::ParseTable;
    use crate::parser_v4::ParseNode;
    use adze_glr_core::SymbolMetadata;
    use adze_ir::{FieldId, Grammar, ProductionId, Rule, Symbol, SymbolId};

    fn symbol_metadata(name: &str, symbol_id: SymbolId, is_named: bool) -> SymbolMetadata {
        SymbolMetadata {
            name: name.to_string(),
            is_visible: true,
            is_named,
            is_supertype: false,
            is_terminal: !is_named,
            is_extra: false,
            is_fragile: false,
            symbol_id,
        }
    }

    fn table() -> ParseTable {
        let mut table = ParseTable::default();
        table.symbol_metadata = vec![
            symbol_metadata("ERROR", SymbolId(0), true),
            symbol_metadata("num", SymbolId(1), false),
            symbol_metadata("word", SymbolId(2), false),
            symbol_metadata("source_file", SymbolId(10), true),
            symbol_metadata("Payload", SymbolId(11), true),
            symbol_metadata("_Payload_Number", SymbolId(12), true),
            symbol_metadata("_Payload_Word", SymbolId(13), true),
        ];
        table.symbol_count = table.symbol_metadata.len();
        table.index_to_symbol = table
            .symbol_metadata
            .iter()
            .map(|metadata| metadata.symbol_id)
            .collect();
        table.field_names = vec!["value".to_string()];
        table
    }

    fn rule(lhs: u16, rhs: Vec<Symbol>, fields: Vec<(FieldId, usize)>, id: u16) -> Rule {
        Rule {
            lhs: SymbolId(lhs),
            rhs,
            fields,
            precedence: None,
            associativity: None,
            production_id: ProductionId(id),
        }
    }

    /// `Payload -> num[value] | word[value]`, reached from `source_file`.
    fn direct_grammar() -> Grammar {
        let mut grammar = Grammar::new("multi_alternative".to_string());
        grammar.start_symbol = Some(SymbolId(10));
        grammar
            .rule_names
            .insert(SymbolId(10), "source_file".to_string());
        grammar
            .rule_names
            .insert(SymbolId(11), "Payload".to_string());
        grammar.fields.insert(FieldId(1), "value".to_string());
        grammar.add_rule(rule(10, vec![Symbol::NonTerminal(SymbolId(11))], vec![], 0));
        grammar.add_rule(rule(
            11,
            vec![Symbol::Terminal(SymbolId(1))],
            vec![(FieldId(1), 0)],
            1,
        ));
        grammar.add_rule(rule(
            11,
            vec![Symbol::Terminal(SymbolId(2))],
            vec![(FieldId(1), 0)],
            2,
        ));
        grammar
    }

    /// `Payload -> _Payload_Number | _Payload_Word`, with `value` on each
    /// hidden variant's own all-leaf rule.
    fn hidden_variant_grammar() -> Grammar {
        let mut grammar = direct_grammar();
        grammar
            .rule_names
            .insert(SymbolId(12), "_Payload_Number".to_string());
        grammar
            .rule_names
            .insert(SymbolId(13), "_Payload_Word".to_string());
        for (id, helper, token) in [(3u16, 12u16, 1u16), (4, 13, 2)] {
            let index = (token - 1) as usize;
            grammar.rules.get_mut(&SymbolId(11)).unwrap()[index] =
                rule(11, vec![Symbol::NonTerminal(SymbolId(helper))], vec![], id);
            grammar.add_rule(rule(
                helper,
                vec![Symbol::Terminal(SymbolId(token))],
                vec![(FieldId(1), 0)],
                id + 10,
            ));
        }
        grammar
    }

    fn leaf(symbol: SymbolId, start: usize, end: usize, field: Option<&str>) -> ParseNode {
        ParseNode {
            symbol,
            symbol_id: symbol,
            start_byte: start,
            end_byte: end,
            field_name: field.map(str::to_string),
            alias_symbol_id: None,
            children: Vec::new(),
        }
    }

    fn document_with(
        grammar: &Grammar,
        source: &str,
        payload_children: Vec<ParseNode>,
    ) -> AdzeDocument {
        document_with_table(grammar, source, payload_children, &table())
    }

    fn document_with_table(
        grammar: &Grammar,
        source: &str,
        payload_children: Vec<ParseNode>,
        table: &ParseTable,
    ) -> AdzeDocument {
        document_with_errors(grammar, source, payload_children, table, 0)
    }

    fn document_with_errors(
        grammar: &Grammar,
        source: &str,
        payload_children: Vec<ParseNode>,
        table: &ParseTable,
        errors: usize,
    ) -> AdzeDocument {
        let payload = ParseNode {
            symbol: SymbolId(11),
            symbol_id: SymbolId(11),
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children: payload_children,
        };
        let root = ParseNode {
            symbol: SymbolId(10),
            symbol_id: SymbolId(10),
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children: vec![payload],
        };
        AdzeDocument::from_parse_result(source, root, errors, "multi_alternative", grammar, table)
    }

    #[cfg(feature = "query")]
    #[test]
    fn checked_spliced_field_survives_an_empty_numeric_field_table() {
        use crate::query::{compile_query_for_document, matcher_v2::QueryMatcher};
        for optional in [true, false] {
            let mut grammar = direct_grammar();
            let rules = grammar.rules.get_mut(&SymbolId(11)).unwrap();
            rules.truncate(1);
            if optional {
                rules[0].rhs[0] = Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(1))));
            }
            grammar.normalize();
            let mut table = table();
            table.field_names.clear();
            table.symbol_metadata[1].is_named = true;
            let doc = document_with_table(
                &grammar,
                "7",
                vec![leaf(SymbolId(1), 0, 1, Some("value"))],
                &table,
            );
            let id = node_with_id(&doc, SymbolId(1));
            let owner = node_with_id(&doc, SymbolId(11));
            let token = doc.tree().node(id).unwrap();
            assert_eq!(token.field_name(), Some("value"));
            assert_eq!(token.field_id(), None);
            assert!(doc.language().fields().is_empty());
            let view = doc.field_projection_view(owner, &["value"]).unwrap();
            assert_eq!(
                view.nodes("value").map(|n| n.node_id()).collect::<Vec<_>>(),
                [id]
            );
            let query = compile_query_for_document("(Payload value: (num @n))", &doc).unwrap();
            let matcher = QueryMatcher::new(&query, "", &[]);
            assert!(matcher.matches_document(&doc).is_empty());
            let matches = matcher.matches_document_checked(&doc).unwrap();
            assert_eq!(matches.len(), 1, "optional={optional}");
            assert_eq!(matches[0].captures[0].node_id, id);
        }
    }

    /// Payload selects the token directly (direct alternatives, or a hidden
    /// wrapper whose single child was spliced into the owner).
    fn flat_document(grammar: &Grammar, source: &str, token: SymbolId) -> AdzeDocument {
        document_with(
            grammar,
            source,
            vec![leaf(token, 0, source.len(), Some("value"))],
        )
    }

    /// Payload selects one materialized hidden wrapper around the token.
    fn wrapped_document(
        grammar: &Grammar,
        source: &str,
        token: SymbolId,
        helper: SymbolId,
    ) -> AdzeDocument {
        let wrapper = ParseNode {
            symbol: helper,
            symbol_id: helper,
            start_byte: 0,
            end_byte: source.len(),
            field_name: None,
            alias_symbol_id: None,
            children: vec![leaf(token, 0, source.len(), Some("value"))],
        };
        document_with(grammar, source, vec![wrapper])
    }

    #[cfg(feature = "query")]
    #[test]
    fn legacy_positional_fields_override_physical_tags_in_checked_queries() {
        use crate::query::{compile_query_for_document, matcher_v2::QueryMatcher};
        let mut grammar = direct_grammar();
        let rules = grammar.rules.get_mut(&SymbolId(11)).unwrap();
        rules.truncate(1);
        let num = Symbol::Terminal(SymbolId(1));
        rules[0].rhs = vec![num.clone(), num.clone(), Symbol::Optional(Box::new(num))];
        rules[0].fields = vec![(FieldId(1), 2)];
        grammar.normalize();
        let owners = adze_tablegen::field_projection::for_grammar(&grammar);
        let plan = plan_for(&grammar, SymbolId(11));
        let helper = plan.alternatives[0].rhs[2];
        let mut table = table();
        table.symbol_metadata[1].is_named = true;
        let mut doc = document_with_table(
            &grammar,
            "78",
            vec![
                leaf(SymbolId(1), 0, 1, None),
                leaf(SymbolId(1), 1, 2, Some("value")),
                leaf(helper, 2, 2, None),
            ],
            &table,
        );
        doc.bind_projection_owners(
            owners,
            FieldSource::Generated { tagged: false },
            &BTreeSet::new(),
        );
        let id = node_with_id(&doc, SymbolId(11));
        let view = doc.field_projection_view(id, &["value"]).unwrap();
        assert_eq!(view.nodes("value").count(), 0);
        let query = compile_query_for_document("(Payload value: (num @n))", &doc).unwrap();
        let matcher = QueryMatcher::new(&query, "", &[]);
        assert_eq!(matcher.matches_document(&doc).len(), 1);
        assert!(matcher.matches_document_checked(&doc).unwrap().is_empty());
    }

    #[cfg(feature = "query")]
    #[test]
    fn legacy_alternative_without_fields_cannot_recover_a_stale_tag() {
        use crate::query::{compile_query_for_document, matcher_v2::QueryMatcher};
        let mut grammar = direct_grammar();
        let second = &mut grammar.rules.get_mut(&SymbolId(11)).unwrap()[1];
        second.rhs.insert(0, Symbol::Terminal(SymbolId(1)));
        second.fields.clear();
        let owners = adze_tablegen::field_projection::for_grammar(&grammar);
        let mut table = table();
        table.symbol_metadata[1].is_named = true;
        let mut doc = document_with_table(
            &grammar,
            "7x",
            vec![
                leaf(SymbolId(1), 0, 1, Some("value")),
                leaf(SymbolId(2), 1, 2, None),
            ],
            &table,
        );
        doc.bind_projection_owners(
            owners,
            FieldSource::Generated { tagged: false },
            &BTreeSet::new(),
        );
        let id = node_with_id(&doc, SymbolId(11));
        let view = doc.field_projection_view(id, &["value"]).unwrap();
        assert_eq!(view.nodes("value").count(), 0);
        let query = compile_query_for_document("(Payload value: (num @n))", &doc).unwrap();
        let matcher = QueryMatcher::new(&query, "", &[]);
        assert_eq!(matcher.matches_document(&doc).len(), 1);
        assert!(matcher.matches_document_checked(&doc).unwrap().is_empty());
        let unfielded = compile_query_for_document("(Payload (num @n))", &doc).unwrap();
        assert_eq!(unfielded.matches_document(&doc).unwrap().len(), 1);
    }

    #[cfg(feature = "query")]
    #[test]
    fn legacy_positional_direct_fields_have_no_numeric_tag_requirement() {
        let mut grammar = direct_grammar();
        grammar.rules.get_mut(&SymbolId(11)).unwrap().truncate(1);
        let owners = adze_tablegen::field_projection::for_grammar(&grammar);
        let mut table = table();
        table.symbol_metadata[1].is_named = true;
        let mut doc =
            document_with_table(&grammar, "7", vec![leaf(SymbolId(1), 0, 1, None)], &table);
        doc.bind_projection_owners(
            owners,
            FieldSource::Generated { tagged: false },
            &BTreeSet::new(),
        );
        let id = node_with_id(&doc, SymbolId(11));
        let view = doc.field_projection_view(id, &["value"]).unwrap();
        let expected = view.nodes("value").next().unwrap().node_id();
        let query =
            crate::query::compile_query_for_document("(Payload value: (num @n))", &doc).unwrap();
        let found = query.matches_document(&doc).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].captures[0].node_id, expected);
    }

    #[test]
    #[cfg(feature = "query")]
    fn legacy_recovered_direct_matches_only_the_selected_physical_tag() {
        use crate::query::compile_query_for_document;
        let mut grammar = direct_grammar();
        let rules = grammar.rules.get_mut(&SymbolId(11)).unwrap();
        rules.truncate(1);
        rules[0].rhs.push(Symbol::Terminal(SymbolId(1)));
        let owners = adze_tablegen::field_projection::for_grammar(&grammar);
        let mut table = table();
        table.symbol_metadata[1].is_named = true;
        for tagged in [Some(0), Some(1), None] {
            let mut doc = document_with_errors(
                &grammar,
                "78",
                (0..2)
                    .map(|i| {
                        leaf(
                            SymbolId(1),
                            i,
                            i + 1,
                            (tagged == Some(i)).then_some("value"),
                        )
                    })
                    .collect(),
                &table,
                1,
            );
            doc.bind_projection_owners(
                owners.clone(),
                FieldSource::Generated { tagged: false },
                &BTreeSet::new(),
            );
            assert_eq!(doc.outcome(), ParseOutcome::Recovered);
            let query = compile_query_for_document("(Payload value: (num @x))", &doc).unwrap();
            let found = query.matches_document(&doc).unwrap();
            assert_eq!(found.len(), usize::from(tagged == Some(0)), "{tagged:?}");
            if let Some(m) = found.first() {
                let node = doc.tree().node(m.captures[0].node_id).unwrap();
                assert_eq!(node.utf8_text().unwrap(), "7");
            }
        }
    }

    #[test]
    fn out_of_order_legacy_program_projects_in_source_order() {
        let mut grammar = direct_grammar();
        let rules = grammar.rules.get_mut(&SymbolId(11)).unwrap();
        rules.truncate(1);
        rules[0]
            .rhs
            .push(Symbol::Optional(Box::new(Symbol::Terminal(SymbolId(1)))));
        rules[0].fields.push((FieldId(1), 1));
        grammar.normalize();
        let mut owners = adze_tablegen::field_projection::for_grammar(&grammar);
        let payload = owners
            .iter_mut()
            .find(|owner| owner.owner == SymbolId(11))
            .unwrap();
        let fields = &mut payload.alternatives[0].fields;
        fields.sort_by_key(|field| std::cmp::Reverse(field.position));
        assert_eq!(
            fields
                .iter()
                .map(|field| field.position)
                .collect::<Vec<_>>(),
            [1, 0]
        );
        let mut table = table();
        table.symbol_metadata[1].is_named = true;
        let mut doc = document_with_table(
            &grammar,
            "78",
            vec![
                leaf(SymbolId(1), 0, 1, Some("value")),
                leaf(SymbolId(1), 1, 2, Some("value")),
            ],
            &table,
        );
        doc.bind_projection_owners(
            owners,
            FieldSource::Generated { tagged: true },
            &BTreeSet::new(),
        );
        let id = node_with_id(&doc, SymbolId(11));
        let view = doc.field_projection_view(id, &["value"]).unwrap();
        let ids: Vec<_> = view.nodes("value").map(|t| t.node_id()).collect();
        assert_eq!(ids.len(), 2);
        assert_eq!(doc.tree().node(ids[0]).unwrap().byte_range(), 0..1);
        assert_eq!(doc.tree().node(ids[1]).unwrap().byte_range(), 1..2);
        #[cfg(feature = "query")]
        {
            let query =
                crate::query::compile_query_for_document("(Payload value: (num @n)+)", &doc)
                    .unwrap();
            let found = query.matches_document(&doc).unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(
                found[0]
                    .captures
                    .iter()
                    .map(|c| c.node_id)
                    .collect::<Vec<_>>(),
                ids
            );
        }
    }

    fn node_with_id(document: &AdzeDocument, symbol: SymbolId) -> NodeId {
        (0..document.tree().node_count())
            .map(NodeId::new)
            .find(|id| document.tree().node(*id).unwrap().grammar_id() == symbol)
            .expect("node exists")
    }

    fn run_plan(
        document: &AdzeDocument,
        node: NodeId,
        plan: &OwnerProjection,
        direct: bool,
        grammar: &Grammar,
    ) -> Result<BTreeMap<String, Vec<NodeId>>, FieldProjectionError> {
        let owners = adze_tablegen::field_projection::for_grammar(grammar);
        let source = if direct {
            FieldSource::Generated { tagged: true }
        } else {
            FieldSource::Generated { tagged: false }
        };
        let programs = Programs::new(&owners, document, source);
        project_owner(document, node, plan, source, &programs).map(|p| p.targets)
    }

    fn plan_for(grammar: &Grammar, owner: SymbolId) -> OwnerProjection {
        adze_tablegen::field_projection::for_grammar(grammar)
            .into_iter()
            .find(|plan| plan.owner == owner)
            .expect("owner is admitted")
    }

    #[test]
    fn test_fields_are_projected_once_on_first_use_and_shared_by_clones() {
        let document = document_with_table(
            &direct_grammar(),
            "7",
            vec![leaf(SymbolId(1), 0, 1, Some("value"))],
            &table(),
        );
        let index = &document.snapshot.projection.index;
        assert!(
            index.get().is_none(),
            "building a document projects nothing"
        );

        let copy = document.clone();
        let owner = node_with_id(&copy, SymbolId(11));
        copy.validate_fields_strict_at(owner).unwrap();
        let first = index.get().expect("a clone's first use fills the index");
        document.validate_fields_strict_at(owner).unwrap();
        assert!(std::ptr::eq(first, index.get().unwrap()));
    }

    #[test]
    fn test_multi_alternative_projection_selects_the_matching_alternative() {
        let grammar = direct_grammar();
        let plan = plan_for(&grammar, SymbolId(11));
        assert_eq!(plan.alternatives.len(), 2);
        for (source, token) in [("7", SymbolId(1)), ("x", SymbolId(2))] {
            let document = flat_document(&grammar, source, token);
            let payload = node_with_id(&document, SymbolId(11));
            assert_eq!(
                document.validate_fields_strict_at(payload),
                Ok(()),
                "{source}"
            );
            let view = document
                .field_projection_view(payload, &["value"])
                .expect("the matching alternative is admitted");
            let targets: Vec<_> = view.nodes("value").map(|target| target.node_id()).collect();
            assert_eq!(targets.len(), 1, "{source}");
            assert_eq!(
                document.tree().node(targets[0]).unwrap().grammar_id(),
                token,
                "{source}"
            );
            assert_eq!(
                document.tree().node(targets[0]).unwrap().utf8_text(),
                Ok(source)
            );
        }
    }

    #[test]
    fn test_multi_alternative_projection_rejects_a_wrong_target() {
        let grammar = direct_grammar();
        let document = flat_document(&grammar, "7", SymbolId(1));
        let payload = node_with_id(&document, SymbolId(11));
        let mut plan = plan_for(&grammar, SymbolId(11));
        // The number alternative must not project the word target.
        plan.alternatives[0].fields[0].target = SymbolId(2);
        assert_eq!(
            run_plan(&document, payload, &plan, true, &grammar),
            Err(FieldProjectionError::Incomplete { node: payload }),
            "a wrong per-alternative target must still fail"
        );
        // The same refuses without the direct-certified shortcut.
        assert_eq!(
            run_plan(&document, payload, &plan, false, &grammar),
            Err(FieldProjectionError::Incomplete { node: payload })
        );
    }

    #[test]
    fn test_zero_or_multiple_matching_alternatives_are_incomplete() {
        let grammar = direct_grammar();
        let mut plan = plan_for(&grammar, SymbolId(11));
        plan.alternatives[1] = plan.alternatives[0].clone();
        // An exact copy, as from a second alias, names the same targets.
        let document = flat_document(&grammar, "7", SymbolId(1));
        let payload = node_with_id(&document, SymbolId(11));
        assert!(run_plan(&document, payload, &plan, true, &grammar).is_ok());
        // Another field for the same symbols is ambiguous.
        plan.alternatives[1].fields[0].name = "other".into();
        for (source, token) in [("7", 1), ("x", 2)] {
            let document = flat_document(&grammar, source, SymbolId(token));
            let payload = node_with_id(&document, SymbolId(11));
            assert_eq!(
                run_plan(&document, payload, &plan, true, &grammar),
                Err(FieldProjectionError::Incomplete { node: payload }),
            );
        }
    }

    #[test]
    fn test_multi_alternative_projection_rejects_a_stale_alternative() {
        let grammar = direct_grammar();
        let document = flat_document(&grammar, "x", SymbolId(2));
        let payload = node_with_id(&document, SymbolId(11));
        let mut plan = plan_for(&grammar, SymbolId(11));
        // Drop the selected word alternative: the remaining program describes
        // another alternative, so the selected node stays incomplete instead of
        // projecting the number target.
        plan.alternatives.remove(1);
        assert_eq!(
            run_plan(&document, payload, &plan, true, &grammar),
            Err(FieldProjectionError::Incomplete { node: payload }),
            "a stale alternative list must refuse the owner"
        );
    }

    #[test]
    fn test_hidden_variant_projection_descends_the_explicit_helper() {
        let grammar = hidden_variant_grammar();
        let plan = plan_for(&grammar, SymbolId(11));
        assert_eq!(plan.alternatives.len(), 2);
        for (source, token, helper) in [
            ("7", SymbolId(1), SymbolId(12)),
            ("x", SymbolId(2), SymbolId(13)),
        ] {
            let document = wrapped_document(&grammar, source, token, helper);
            let payload = node_with_id(&document, SymbolId(11));
            assert_eq!(
                document.validate_fields_strict_at(payload),
                Ok(()),
                "{source}"
            );
            let view = document
                .field_projection_view(payload, &["value"])
                .expect("the hidden variant's declared field is projected");
            let targets: Vec<_> = view.nodes("value").map(|target| target.node_id()).collect();
            assert_eq!(targets.len(), 1, "{source}");
            assert_eq!(
                document.tree().node(targets[0]).unwrap().grammar_id(),
                token,
                "{source}"
            );
            assert_eq!(
                document.tree().node(targets[0]).unwrap().utf8_text(),
                Ok(source)
            );
        }
    }

    #[test]
    fn test_hidden_variant_projection_accepts_a_spliced_child() {
        // If the selected tree splices a hidden wrapper's single child into the
        // owner, the explicit transition still names the same target.
        let grammar = hidden_variant_grammar();
        let document = flat_document(&grammar, "x", SymbolId(2));
        let payload = node_with_id(&document, SymbolId(11));
        let view = document
            .field_projection_view(payload, &["value"])
            .expect("the spliced child is the declared target");
        let targets: Vec<_> = view.nodes("value").map(|target| target.node_id()).collect();
        assert_eq!(targets.len(), 1);
        assert_eq!(
            document.tree().node(targets[0]).unwrap().utf8_text(),
            Ok("x")
        );
    }

    #[test]
    fn test_hidden_variant_projection_rejects_a_wrong_inner_slot() {
        let grammar = hidden_variant_grammar();
        let document = wrapped_document(&grammar, "7", SymbolId(1), SymbolId(12));
        let payload = node_with_id(&document, SymbolId(11));
        let mut plan = plan_for(&grammar, SymbolId(11));
        // The hidden wrapper has a single inner slot; a stale ordinal must not
        // fall back to another child.
        plan.alternatives[0].fields[0]
            .transparent
            .as_mut()
            .unwrap()
            .position = 1;
        assert_eq!(
            run_plan(&document, payload, &plan, true, &grammar),
            Err(FieldProjectionError::Incomplete { node: payload })
        );
        // A different target identity is refused too.
        let mut plan = plan_for(&grammar, SymbolId(11));
        plan.alternatives[0].fields[0].target = SymbolId(2);
        assert_eq!(
            run_plan(&document, payload, &plan, true, &grammar),
            Err(FieldProjectionError::Incomplete { node: payload })
        );
    }
}
