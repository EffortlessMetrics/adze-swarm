//! Versioned Rust metadata co-generated with a native language.
//!
//! This sidecar transports canonical grammar facts that the native parsing ABI
//! cannot represent. It does not extend or reinterpret `TSLanguage`.

#[cfg(feature = "pure-rust")]
use crate::generated_identity::matches_language;
use crate::pure_parser::TSLanguage;
#[cfg(not(feature = "pure-rust"))]
fn matches_language(left: &'static TSLanguage, right: &'static TSLanguage) -> bool {
    std::ptr::eq(left, right)
}

/// Supported generated field-schema transport format.
pub const FIELD_SCHEMA_FORMAT_VERSION: u32 = 1;

/// A canonical owner/field fact emitted by the grammar generator.
#[derive(Clone, Copy, Debug)]
pub struct GeneratedFieldFact {
    /// Public grammar identity of the owning node kind.
    pub owner: u16,
    /// Canonical field name.
    pub name: &'static str,
    /// Whether every alternative requires this field.
    pub required: bool,
    /// Whether this field admits multiple children.
    pub multiple: bool,
    /// Canonical leaf targets, in public grammar identity space.
    pub targets: &'static [u16],
}

/// A canonical non-field child fact for one owning node kind.
#[derive(Clone, Copy, Debug)]
pub struct GeneratedChildFact {
    /// Public grammar identity of the owning node kind.
    pub owner: u16,
    /// Whether every alternative requires an unfielded child.
    pub required: bool,
    /// Whether the owner admits multiple unfielded children (repeat carrier).
    pub multiple: bool,
    /// Canonical leaf targets, in public grammar identity space.
    pub targets: &'static [u16],
}

/// Resolved subtype targets for one declared supertype.
#[derive(Clone, Copy, Debug)]
pub struct GeneratedSubtypeFact {
    /// Public grammar identity of the supertype.
    pub supertype: u16,
    /// Canonical subtype leaf targets, in public grammar identity space.
    pub targets: &'static [u16],
}

/// Canonical field facts bound to one immutable generated native language.
///
/// Constructed by generated Rust code, alongside the language and its tables.
/// The version and revision describe this schema, not a whole-grammar digest.
#[derive(Clone, Copy)]
pub struct GeneratedFieldSchemaV1 {
    /// Transport format version.
    pub format_version: u32,
    /// Revision of the canonical generator's schema semantics.
    pub schema_revision: u32,
    /// Native language whose complete grammar produced these facts.
    pub language: &'static TSLanguage,
    /// Public grammar identities in native table-column order.
    pub public_symbols: &'static [u16],
    /// Field names in native field-name table order (document field ids are one-based).
    pub field_names: &'static [&'static str],
    /// Canonical facts; never reconstructed from native production metadata.
    pub facts: &'static [GeneratedFieldFact],
    /// Canonical non-field child facts per owner (node-types `children`).
    pub children: &'static [GeneratedChildFact],
    /// Resolved subtype targets per declared supertype.
    pub subtypes: &'static [GeneratedSubtypeFact],
}

/// Native language and its co-generated canonical metadata.
#[derive(Clone, Copy)]
pub struct GeneratedLanguageDescriptor {
    /// Native parsing tables.
    pub language: &'static TSLanguage,
    /// Canonical schema emitted from the same prepared grammar.
    pub field_schema: GeneratedFieldSchemaV1,
}

/// A descriptor does not match the language or supported schema contract.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum GeneratedSchemaError {
    /// The transport format is unsupported.
    #[error("unsupported generated field-schema format {0}")]
    UnsupportedFormat(u32),
    /// Projection origin references, versions or language/schema binding are invalid.
    #[error("invalid generated field projection")]
    InvalidProjection,
    /// The generator's semantic revision is unsupported.
    #[error("unsupported canonical field-schema revision {0}")]
    UnsupportedRevision(u32),
    /// The sidecar belongs to another native language object.
    #[error("generated field schema belongs to a different native language")]
    LanguageIdentity,
    /// The native/public identity table differs from the generated snapshot.
    #[error("generated field schema public-symbol table mismatch")]
    PublicSymbols,
    /// The field-id/name table differs from the generated snapshot.
    #[error("generated field schema field-name table mismatch")]
    FieldNames,
    /// A fact references an unknown owner, field or target, or duplicates a fact.
    #[error("invalid generated field fact for owner {owner}, field {field:?}")]
    InvalidFact {
        /// Public owner identity.
        owner: u16,
        /// Canonical field name.
        field: &'static str,
    },
    /// A child fact references an unknown owner or target, is empty, or duplicates an owner.
    #[error("invalid generated child fact for owner {owner}")]
    InvalidChildFact {
        /// Public owner identity.
        owner: u16,
    },
    /// A subtype fact references an unknown supertype or target, is empty,
    /// lists itself, or duplicates a supertype.
    #[error("invalid generated subtype fact for supertype {supertype}")]
    InvalidSubtypeFact {
        /// Public supertype identity.
        supertype: u16,
    },
}

impl GeneratedLanguageDescriptor {
    /// Check language identity, versions and the identity tables before use.
    ///
    /// As with native parsing, the supplied language must obey `TSLanguage`'s
    /// immutable, valid static table contract. This validates metadata pairing;
    /// it cannot validate arbitrary raw pointers supplied by unsafe code.
    pub fn validate(&self) -> Result<(), GeneratedSchemaError> {
        use GeneratedSchemaError as E;
        let schema = &self.field_schema;
        if schema.format_version != FIELD_SCHEMA_FORMAT_VERSION {
            return Err(E::UnsupportedFormat(schema.format_version));
        }
        if schema.schema_revision != adze_tablegen::field_schema::FIELD_SCHEMA_REVISION {
            return Err(E::UnsupportedRevision(schema.schema_revision));
        }
        if !matches_language(self.language, schema.language) {
            return Err(E::LanguageIdentity);
        }
        let language = self.language;
        if schema.public_symbols.len() != language.symbol_count as usize
            || language.public_symbol_map.is_null()
        {
            return Err(E::PublicSymbols);
        }
        // SAFETY: the native language contract provides symbol_count static entries.
        let native_symbols = unsafe {
            std::slice::from_raw_parts(language.public_symbol_map, language.symbol_count as usize)
        };
        if native_symbols != schema.public_symbols {
            return Err(E::PublicSymbols);
        }
        let public: std::collections::BTreeSet<_> = native_symbols.iter().copied().collect();
        if public.len() != native_symbols.len() {
            return Err(E::PublicSymbols);
        }
        if schema.field_names.len() != language.field_count as usize
            || (language.field_count != 0 && language.field_names.is_null())
        {
            return Err(E::FieldNames);
        }
        for (index, expected) in schema.field_names.iter().enumerate() {
            // SAFETY: native field_names has field_count static, NUL-terminated
            // names; this native table is zero-based.
            let pointer = unsafe { *language.field_names.add(index) };
            if pointer.is_null()
                || unsafe { std::ffi::CStr::from_ptr(pointer.cast()) }.to_bytes()
                    != expected.as_bytes()
            {
                return Err(E::FieldNames);
            }
        }
        let is_non_token = |id: u16| {
            native_symbols
                .iter()
                .position(|candidate| *candidate == id)
                .is_some_and(|column| column >= language.token_count as usize)
        };
        let targets_valid = |targets: &[u16]| {
            !targets.is_empty()
                && targets.iter().all(|target| public.contains(target))
                && targets
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    == targets.len()
        };
        let mut seen_children = std::collections::BTreeSet::new();
        for fact in schema.children {
            if !is_non_token(fact.owner)
                || !seen_children.insert(fact.owner)
                || !targets_valid(fact.targets)
            {
                return Err(E::InvalidChildFact { owner: fact.owner });
            }
        }
        let mut seen_subtypes = std::collections::BTreeSet::new();
        for fact in schema.subtypes {
            if !is_non_token(fact.supertype)
                || !seen_subtypes.insert(fact.supertype)
                || !targets_valid(fact.targets)
                || fact.targets.contains(&fact.supertype)
            {
                return Err(E::InvalidSubtypeFact {
                    supertype: fact.supertype,
                });
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for fact in schema.facts {
            let owner_column = native_symbols.iter().position(|id| *id == fact.owner);
            if owner_column.is_none_or(|column| column < language.token_count as usize)
                || !schema.field_names.contains(&fact.name)
                || !seen.insert((fact.owner, fact.name))
                || fact.targets.iter().any(|target| !public.contains(target))
                || fact
                    .targets
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    != fact.targets.len()
            {
                return Err(E::InvalidFact {
                    owner: fact.owner,
                    field: fact.name,
                });
            }
        }
        Ok(())
    }
}

/// One source field occurrence in a generated selected-node projection.
#[derive(Clone, Copy, Debug)]
pub struct GeneratedFieldOccurrence {
    /// Canonical field name.
    pub name: &'static str,
    /// Prepared RHS slot of the owning alternative, excluding non-RHS extras.
    pub position: usize,
    /// Actual target grammar identity.
    pub target: u16,
    /// Explicit optional carrier transition, if present.
    pub optional: Option<GeneratedOptionalCarrier>,
    /// Explicit repeat carrier transition, if present (revision 3 and later).
    pub repeat: Option<GeneratedRepeatCarrier>,
    /// Explicit hidden-helper transition from revision 4 onward. In a
    /// revision-5 vector, this accompanies `repeat` and identifies the
    /// element site in the base or delimiter pair.
    pub transparent: Option<GeneratedTransparentCarrier>,
}
/// A producer-declared optional carrier with retained or unary-elided form.
#[derive(Clone, Copy, Debug)]
pub struct GeneratedOptionalCarrier {
    /// Allocated helper grammar identity.
    pub helper: u16,
    /// Present syntax alternative ordinal (never ProductionId).
    pub present_alternative: usize,
    /// Empty syntax alternative ordinal (never ProductionId).
    pub empty_alternative: usize,
}
/// A producer-declared recursive repeat carrier (revision 3 and later).
#[derive(Clone, Copy, Debug)]
pub struct GeneratedRepeatCarrier {
    /// Producer-certified entry grammar identity named by the owner slot.
    ///
    /// Equal to [`Self::helper`] for an untransformed carrier. After
    /// left-recursion elimination the slot names an entry helper that leads to
    /// the self-recursive loop helper carrying the ordinals below.
    pub entry: u16,
    /// Allocated loop-helper grammar identity; the ordinals below index its
    /// rule list.
    pub helper: u16,
    /// Recursive alternative ordinal (`helper item` before left-recursion
    /// elimination, `item helper` afterwards).
    pub recursive_alternative: usize,
    /// Base alternative ordinal. The mandatory item of a `OneOrMore`
    /// repeat moves from this base to the entry rule during optimization.
    pub empty_alternative: usize,
}
/// A producer-declared helper transition (revision 4 and later).
#[derive(Clone, Copy, Debug)]
pub struct GeneratedTransparentCarrier {
    /// Hidden helper occupying the field's prepared slot.
    pub helper: u16,
    /// Slot inside that helper's single alternative holding the target.
    pub position: usize,
}
/// A checked, producer-declared vector path. Combining a repeat with a
/// transition has this meaning only in a revision-5 generated program.
#[derive(Clone, Copy)]
pub(crate) struct GeneratedVector {
    pub(crate) repeat: GeneratedRepeatCarrier,
    #[cfg_attr(
        not(feature = "pure-rust"),
        expect(dead_code, reason = "only document conversion reads it")
    )]
    pub(crate) element: &'static str,
    /// Sequence helper and separator grammar identity for a delimited tail.
    pub(crate) separator: Option<(u16, u16)>,
    /// Whether the list has a second alternative that ends with a separator.
    #[cfg_attr(
        not(feature = "pure-rust"),
        expect(dead_code, reason = "only document conversion reads it")
    )]
    pub(crate) trailing: bool,
}

impl GeneratedVector {
    pub(crate) fn checked(
        owner: u16,
        field: &GeneratedFieldOccurrence,
        programs: &std::collections::BTreeMap<u16, &GeneratedOwnerProjection>,
    ) -> Option<Self> {
        Self::checked_with(owner, field, |id| programs.get(&id).copied())
    }

    /// Direct extractors already have the immutable projection slice.
    /// Share the same checks without building a map at each list occurrence.
    pub(crate) fn checked_with<'a>(
        owner: u16,
        field: &GeneratedFieldOccurrence,
        program: impl Fn(u16) -> Option<&'a GeneratedOwnerProjection>,
    ) -> Option<Self> {
        let (repeat, transition) = field.repeat.zip(field.transparent)?;
        let entry = repeat.entry;
        let helper = repeat.helper;
        let target = field.target;
        if repeat.empty_alternative != 0
            || repeat.recursive_alternative != 1
            || [entry, helper, transition.helper].contains(&target)
            || [entry, helper, transition.helper].contains(&owner)
            || field
                .optional
                .is_some_and(|o| [entry, helper, transition.helper, owner].contains(&o.helper))
        {
            return None;
        }
        let binding = |rule: &GeneratedOwnerAlternative, position| {
            let [inner] = rule.fields else { return None };
            (inner.target == target
                && inner.position == position
                && inner.optional.is_none()
                && inner.repeat.is_none()
                && inner.transparent.is_none())
            .then_some(inner.name)
        };
        let rules = program(entry)?.alternatives;
        let (element, separator, trailing) = if entry == helper {
            // Nonempty plain list: entry -> item | entry item.
            let [first, recursive] = rules else {
                return None;
            };
            if transition.helper != entry
                || transition.position != 0
                || first.rhs != [target]
                || recursive.rhs != [entry, target]
                || !recursive.fields.is_empty()
            {
                return None;
            }
            (binding(first, 0)?, None, false)
        } else {
            // Nonempty delimited list: entry -> item loop,
            // loop -> empty | loop pair, pair -> delimiter item. A list that
            // may end with a delimiter adds entry -> item loop delimiter.
            let (first, last) = match rules {
                [first] => (first, None),
                [first, last] => (first, Some(last)),
                _ => return None,
            };
            let [pair] = program(transition.helper)?.alternatives else {
                return None;
            };
            let [delimiter, item] = pair.rhs else {
                return None;
            };
            let element = binding(first, 0)?;
            if transition.position != 1
                || first.rhs != [target, helper]
                || *item != target
                || [entry, helper].contains(&transition.helper)
                || binding(pair, 1)? != element
            {
                return None;
            }
            if let Some(last) = last
                && (last.rhs != [target, helper, *delimiter] || binding(last, 0)? != element)
            {
                return None;
            }
            (
                element,
                Some((transition.helper, *delimiter)),
                last.is_some(),
            )
        };
        Some(Self {
            repeat,
            element,
            separator,
            trailing,
        })
    }
}

/// One prepared alternative of one generated owner program.
#[derive(Clone, Copy, Debug)]
pub struct GeneratedOwnerAlternative {
    /// Ordered prepared RHS grammar identities.
    pub rhs: &'static [u16],
    /// Ordered source field occurrences.
    pub fields: &'static [GeneratedFieldOccurrence],
}
/// Generated program for an owner with one or more source alternatives.
#[derive(Clone, Copy, Debug)]
pub struct GeneratedOwnerProjection {
    /// Source grammar owner.
    pub owner: u16,
    /// Every prepared alternative, in producer order.
    pub alternatives: &'static [GeneratedOwnerAlternative],
}
/// Versioned optional-origin projection sidecar, separate from fact transport.
#[derive(Clone, Copy)]
pub struct GeneratedFieldProjectionV1 {
    /// Projection transport version; currently one.
    pub format_version: u32,
    /// Projection semantics revision. Revision 1 retains positional optional
    /// interpretation; revision 2 additionally certifies direct FIELD observations
    /// on admitted owners without optional transitions; revision 3 adds repeat
    /// carriers expanding to zero/one/several targets; revision 4 adds
    /// per-alternative owner programs and explicit hidden-helper transitions.
    /// Revision 5 is reserved for programs carrying annotated Vec declarations.
    pub projection_revision: u32,
    /// Co-generated native language identity.
    pub language: &'static TSLanguage,
    /// Canonical schema revision paired with this program.
    pub schema_revision: u32,
    /// Admitted owners. Missing owners explicitly lack this capability.
    pub owners: &'static [GeneratedOwnerProjection],
}
/// Additive generated entry descriptor including selected-node projection.
#[derive(Clone, Copy)]
pub struct GeneratedLanguageDescriptorV2 {
    /// Native parsing tables.
    pub language: &'static TSLanguage,
    /// Canonical source field facts.
    pub field_schema: GeneratedFieldSchemaV1,
    /// Optional explicitly versioned projection capability.
    pub field_projection: Option<GeneratedFieldProjectionV1>,
}
impl GeneratedLanguageDescriptorV2 {
    /// Validate fact transport and the projection's language/schema binding.
    pub fn validate(&self) -> Result<(), GeneratedSchemaError> {
        GeneratedLanguageDescriptor {
            language: self.language,
            field_schema: self.field_schema,
        }
        .validate()?;
        let Some(projection) = &self.field_projection else {
            return Ok(());
        };
        let vectors = projection.projection_revision
            == adze_tablegen::field_projection::VECTOR_PROJECTION_REVISION;
        let has_vectors = projection
            .owners
            .iter()
            .flat_map(|owner| owner.alternatives)
            .flat_map(|rule| rule.fields)
            .any(|field| field.repeat.is_some() && field.transparent.is_some());
        if projection.format_version != 1
            || (!vectors && !matches!(projection.projection_revision, 1..=4))
            || vectors != has_vectors
            || projection.schema_revision != self.field_schema.schema_revision
            || !matches_language(projection.language, self.language)
        {
            return Err(GeneratedSchemaError::InvalidProjection);
        }
        let public: std::collections::BTreeSet<_> =
            self.field_schema.public_symbols.iter().copied().collect();
        if projection.owners.is_empty() {
            return Ok(());
        }
        let owners: std::collections::BTreeMap<_, _> = projection
            .owners
            .iter()
            .map(|owner| (owner.owner, owner))
            .collect();
        if owners.len() != projection.owners.len() {
            return Err(GeneratedSchemaError::InvalidProjection);
        }
        if self.language.rules.is_null() || self.language.rule_count == 0 {
            return Err(GeneratedSchemaError::InvalidProjection);
        }
        // SAFETY: as in the native decoder, a valid immutable language supplies
        // exactly rule_count TSRule entries. No RHS identities are reconstructed
        // from aliases; the sidecar supplies those canonical facts.
        let rules = if self.language.rule_count == 0 {
            &[][..]
        } else {
            unsafe {
                std::slice::from_raw_parts(self.language.rules, self.language.rule_count as usize)
            }
        };
        let widths_for = |owner| {
            rules
                .iter()
                .filter(|rule| {
                    self.field_schema.public_symbols.get(rule.lhs as usize) == Some(&owner)
                })
                .map(|rule| rule.rhs_len as usize)
                .collect::<Vec<_>>()
        };
        // A split `RepeatOne` puts its mandatory first item in the entry
        // and leaves an empty loop base. Revision 4 and later supply the
        // entry program needed to verify both symbols of that transition.
        let mandatory_entry = |repeat: GeneratedRepeatCarrier, target: u16| {
            projection.projection_revision >= 4
                && repeat.entry != repeat.helper
                && matches!(owners.get(&repeat.entry).map(|owner| owner.alternatives),
                    Some([entry]) if entry.fields.is_empty() && entry.rhs == [target, repeat.helper])
        };
        for owner in projection.owners {
            if !public.contains(&owner.owner) || owner.alternatives.is_empty() {
                return Err(GeneratedSchemaError::InvalidProjection);
            }
            // The prepared rule list and the declared alternatives must agree
            // as a multiset of RHS widths. A missing, duplicated or stale
            // alternative would otherwise leave the owner partially admitted,
            // and the runtime selects alternatives by identity rather than by
            // ordinal.
            let mut native = widths_for(owner.owner);
            let mut declared: Vec<usize> = owner
                .alternatives
                .iter()
                .map(|alternative| alternative.rhs.len())
                .collect();
            native.sort_unstable();
            declared.sort_unstable();
            if native != declared {
                return Err(GeneratedSchemaError::InvalidProjection);
            }
            if owner.alternatives.len() > 1 && projection.projection_revision < 4 {
                return Err(GeneratedSchemaError::InvalidProjection);
            }
            if owner
                .alternatives
                .iter()
                .any(|alternative| alternative.rhs.iter().any(|id| !public.contains(id)))
            {
                return Err(GeneratedSchemaError::InvalidProjection);
            }
            let facts: Vec<_> = self
                .field_schema
                .facts
                .iter()
                .filter(|fact| fact.owner == owner.owner)
                .collect();
            // Merge the alternatives exactly as the canonical facts do: a
            // field is required only when every alternative provides a
            // mandatory occurrence, multiple when any alternative repeats it,
            // and its targets are the union.
            for fact in &facts {
                let per_alternative: Vec<Vec<&GeneratedFieldOccurrence>> = owner
                    .alternatives
                    .iter()
                    .map(|alternative| {
                        alternative
                            .fields
                            .iter()
                            .filter(|field| field.name == fact.name)
                            .collect()
                    })
                    .collect();
                // A repeat is mandatory if its base or its split entry
                // contributes the first item.
                let required = per_alternative.iter().all(|fields| {
                    fields.iter().any(|field| {
                        field.optional.is_none()
                            && field.repeat.is_none_or(|repeat| {
                                field.transparent.is_some()
                                    || widths_for(repeat.helper).get(repeat.empty_alternative)
                                        == Some(&1)
                                    || mandatory_entry(repeat, field.target)
                            })
                    })
                });
                let multiple = per_alternative.iter().any(|fields| {
                    fields.len() > 1 || fields.iter().any(|field| field.repeat.is_some())
                });
                let targets: std::collections::BTreeSet<_> = per_alternative
                    .iter()
                    .flatten()
                    .map(|field| field.target)
                    .collect();
                let declared: std::collections::BTreeSet<_> =
                    fact.targets.iter().copied().collect();
                if fact.required != required || fact.multiple != multiple || targets != declared {
                    return Err(GeneratedSchemaError::InvalidProjection);
                }
            }
            for alternative in owner.alternatives {
                // In revision 4 multiple fields may share a hidden owner slot,
                // but each must name a distinct inner edge in source order.
                if projection.projection_revision >= 4
                    && !alternative.fields.is_sorted_by(|left, right| {
                        left.position < right.position
                            || (left.position == right.position
                                && matches!((left.transparent, right.transparent),
                                (Some(a), Some(b)) if left.repeat.is_none() && right.repeat.is_none() && a.position < b.position))
                    })
                {
                    return Err(GeneratedSchemaError::InvalidProjection);
                }
                let mut occurrences = std::collections::BTreeSet::new();
                for field in alternative.fields {
                    let carrier = match (field.optional, field.repeat, field.transparent) {
                        (optional, Some(_), Some(_)) if vectors => {
                            let vector = GeneratedVector::checked(owner.owner, field, &owners)
                                .ok_or(GeneratedSchemaError::InvalidProjection)?;
                            if let Some((_, delimiter)) = vector.separator
                                && (widths_for(vector.repeat.helper) != [0, 2]
                                    || self
                                        .field_schema
                                        .public_symbols
                                        .iter()
                                        .position(|id| *id == delimiter)
                                        .is_none_or(|index| {
                                            index >= self.language.token_count as usize
                                        }))
                            {
                                return Err(GeneratedSchemaError::InvalidProjection);
                            }
                            optional.map_or(vector.repeat.entry, |o| o.helper)
                        }
                        (Some(optional), None, None) => optional.helper,
                        // The owner's prepared slot names the producer-declared
                        // entry helper; left-recursion elimination can split it
                        // from the loop whose rule list carries the ordinals.
                        (None, Some(repeat), None) => repeat.entry,
                        (None, None, Some(transparent)) => transparent.helper,
                        (None, None, None) => field.target,
                        _ => return Err(GeneratedSchemaError::InvalidProjection),
                    };
                    let (standalone_repeat, standalone_transition) =
                        if field.repeat.is_some() && field.transparent.is_some() {
                            // The compound transition was validated above.
                            (None, None)
                        } else {
                            (field.repeat, field.transparent)
                        };
                    if alternative.rhs.get(field.position) != Some(&carrier)
                        // Earlier programs have no inner-edge identity. Two
                        // field names cannot claim the same physical slot.
                        || (projection.projection_revision < 4
                            && !occurrences.insert(field.position))
                        || !facts.iter().any(|fact| {
                            fact.name == field.name && fact.targets.contains(&field.target)
                        })
                        || field.optional.is_some_and(|optional| {
                            let widths = widths_for(optional.helper);
                            optional.present_alternative == optional.empty_alternative
                                || optional.helper == field.target
                                || widths.len() != 2
                                || widths.get(optional.present_alternative) != Some(&1)
                                || widths.get(optional.empty_alternative) != Some(&0)
                        })
                        || standalone_repeat.is_some_and(|repeat| {
                            let widths = widths_for(repeat.helper);
                            // Preserve the loop, unit wrapper and copied-loop
                            // shapes. A two-symbol entry needs an explicit
                            // item-to-loop transition with an empty loop base.
                            let mut entry_widths = widths_for(repeat.entry);
                            let mut loop_widths = widths.clone();
                            entry_widths.sort_unstable();
                            loop_widths.sort_unstable();
                            projection.projection_revision < 3
                                || repeat.recursive_alternative == repeat.empty_alternative
                                || repeat.helper == field.target
                                || repeat.entry == field.target
                                || widths.len() != 2
                                || widths.get(repeat.recursive_alternative) != Some(&2)
                                // Zero occurrences admit width 0; the admitted
                                // `OneOrMore` base alternative holds one item.
                                || !matches!(
                                    widths.get(repeat.empty_alternative),
                                    Some(0) | Some(1)
                                )
                                || !(repeat.entry == repeat.helper
                                    || entry_widths == [1]
                                    || entry_widths == loop_widths
                                    || (entry_widths == [2]
                                        && widths.get(repeat.empty_alternative) == Some(&0)
                                        && mandatory_entry(repeat, field.target)))
                        })
                        || standalone_transition.is_some_and(|transparent| {
                            // A width alone cannot distinguish two children
                            // with the same token kind. Check the helper's
                            // own program, including its declared FIELD site.
                            let Some([helper]) =
                                owners.get(&transparent.helper).map(|o| o.alternatives)
                            else {
                                return true;
                            };
                            projection.projection_revision < 4
                                || transparent.helper == field.target
                                || transparent.helper == owner.owner
                                || helper.rhs.get(transparent.position) != Some(&field.target)
                                || (!helper.fields.is_empty()
                                    && (alternative.rhs.len() != 1
                                        || alternative.fields.len() != helper.fields.len()
                                        || !helper.fields.iter().any(|inner| {
                                            inner.position == transparent.position
                                                && inner.name == field.name
                                                && inner.target == field.target
                                                && inner.optional.is_none()
                                                && inner.repeat.is_none()
                                                && inner.transparent.is_none()
                                        })))
                        })
                    {
                        return Err(GeneratedSchemaError::InvalidProjection);
                    }
                }
            }
        }
        Ok(())
    }
}
