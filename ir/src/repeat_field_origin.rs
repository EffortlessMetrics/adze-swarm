//! Allocation-time coordinates for direct explicit-IR `field(Repeat(item))`
//! and `field(RepeatOne(item))` sites.
//! Items may be atoms or nested composites (`Choice`/`Optional`/`Repeat`/
//! `RepeatOne` inside `Repeat`); composite items are recorded opaquely and
//! imply no projection admission (see [`RepeatFieldOrigin::is_nested_composite`]).

use std::collections::HashMap;

use crate::{FieldId, SourceRuleId, Symbol, SymbolId};
use serde::{Deserialize, Serialize};

/// Whether a repeat site admits zero occurrences or requires at least one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RepeatKind {
    /// `Repeat(item)`: zero, one, or several occurrences.
    #[default]
    ZeroOrMore,
    /// `RepeatOne(item)`: one or several occurrences; zero is impossible.
    OneOrMore,
}

fn legacy_entry_helper() -> SymbolId {
    // Sentinel for legacy serialized origins, which had a single helper;
    // the effective entry helper for those is `helper` (see the accessor).
    SymbolId(0)
}

/// Read-only facts recorded by one normalization invocation. All IDs and slots
/// are local to that invocation, not a grammar identity or a selected reduction.
/// Normalization also retains these records on the grammar
/// ([`Grammar::repeat_field_origins`](crate::Grammar)), mirroring the retained
/// optional origins, so later compiler stages can consume the producer record
/// instead of rediscovering the helper shape. No document occurrence is
/// implied until a consumer validates the record against the helper rules.
///
/// External callers can inspect a source coordinate but cannot change it:
/// ```compile_fail
/// fn rewrite(site: &mut adze_ir::RepeatFieldOrigin) {
///     site.source_rhs_position = 99;
/// }
/// ```
/// These coordinates cannot certify a selected branch in any grammar:
/// ```compile_fail
/// fn select(site: &adze_ir::RepeatFieldOrigin, grammar: &adze_ir::Grammar) {
///     site.branch_for(grammar, adze_ir::RuleId(2), adze_ir::RuleId(0));
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RepeatFieldOrigin {
    pub(super) source_rule: SourceRuleId,
    pub(super) source_rhs_position: usize,
    pub(super) lowered_rhs_position: usize,
    pub(super) field: FieldId,
    /// Missing in legacy serialized origins; the accessor then reports
    /// `helper`, which is the only helper those origins could record.
    #[serde(default = "legacy_entry_helper")]
    pub(super) entry_helper: SymbolId,
    pub(super) helper: SymbolId,
    pub(super) item: Symbol,
    /// Missing in legacy serialized origins; defaults to `ZeroOrMore`,
    /// which is the only kind those origins could record.
    #[serde(default)]
    pub(super) kind: RepeatKind,
    pub(super) recursive_alternative: usize,
    pub(super) empty_alternative: usize,
}

impl RepeatFieldOrigin {
    /// Original owner and alternative ordinal, not a shared production slot.
    pub fn source_rule(&self) -> SourceRuleId {
        self.source_rule
    }
    /// Original RHS slot, before sequence flattening.
    pub fn source_rhs_position(&self) -> usize {
        self.source_rhs_position
    }
    /// Slot in the normalized owner's RHS.
    pub fn lowered_rhs_position(&self) -> usize {
        self.lowered_rhs_position
    }
    /// Source field bound at this site.
    pub fn field(&self) -> FieldId {
        self.field
    }
    /// Helper the owner's lowered RHS points at. Equals [`Self::helper`]
    /// until left-recursion elimination splits entry from the loop helper.
    pub fn entry_helper(&self) -> SymbolId {
        if self.entry_helper.0 == 0 {
            self.helper
        } else {
            self.entry_helper
        }
    }
    /// Helper holding the recursive and base alternatives. When it differs
    /// from [`Self::entry_helper`], its recursive alternative is
    /// `item helper` (item-first); otherwise it is `helper item`.
    pub fn helper(&self) -> SymbolId {
        self.helper
    }
    /// Opaque item, preserving terminal/nonterminal/external identity.
    pub fn item(&self) -> &Symbol {
        &self.item
    }
    /// Whether the item is a nested composite (`Choice`, `Optional`,
    /// `Repeat`, `RepeatOne`, or `Sequence`) rather than an atom.
    /// Producer-recorded composite items are not admitted to any
    /// projection revision on this base; consumers must fail closed
    /// (runtime: explicit `Incomplete`) instead of treating the repeat
    /// helper as a leaf target.
    pub fn is_nested_composite(&self) -> bool {
        !matches!(
            self.item,
            Symbol::Terminal(_) | Symbol::NonTerminal(_) | Symbol::External(_) | Symbol::Epsilon
        )
    }
    /// Local ordinal of the emitted recursive helper alternative.
    pub fn recursive_alternative(&self) -> usize {
        self.recursive_alternative
    }
    /// Whether this site is `Repeat` (zero allowed) or `RepeatOne`.
    pub fn kind(&self) -> RepeatKind {
        self.kind
    }
    /// Minimum occurrences this site can produce: 0 or 1 by kind.
    pub fn min_occurrences(&self) -> usize {
        match self.kind {
            RepeatKind::ZeroOrMore => 0,
            RepeatKind::OneOrMore => 1,
        }
    }
    /// Local ordinal of the emitted zero-occurrence helper alternative.
    /// Only meaningful for [`RepeatKind::ZeroOrMore`]; for `RepeatOne` this
    /// slot is the single-occurrence base alternative (see
    /// [`Self::base_alternative`]).
    pub fn empty_alternative(&self) -> usize {
        self.empty_alternative
    }
    /// Local ordinal of the non-recursive helper alternative: epsilon for
    /// `Repeat`, a single item for `RepeatOne`.
    pub fn base_alternative(&self) -> usize {
        self.empty_alternative
    }
    /// Remap retained identities after symbol renumbering; returns false when
    /// the owner or helper has no replacement (the record must be dropped).
    pub(crate) fn remap_symbols(
        &mut self,
        mapping: &std::collections::HashMap<SymbolId, SymbolId>,
    ) -> bool {
        let (Some(&owner), Some(&entry), Some(&helper)) = (
            mapping.get(&self.source_rule.owner),
            mapping.get(&self.entry_helper()),
            mapping.get(&self.helper),
        ) else {
            return false;
        };
        self.source_rule.owner = owner;
        self.entry_helper = entry;
        self.helper = helper;
        match &mut self.item {
            Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => {
                if let Some(&new) = mapping.get(id) {
                    *id = new;
                }
            }
            _ => {}
        }
        true
    }
}

/// Remap caller-held repeat-field origins after symbol renumbering.
///
/// Mirrors [`crate::remap_compiler_identity`] for the stored optional
/// origins: an origin is retained only when both its source owner and its
/// allocated helper survive the renumbering, and its opaque item symbol is
/// remapped recursively. Origins whose owner or helper has no mapped
/// successor are dropped rather than left pointing at stale symbol IDs.
pub fn remap_repeat_field_origins(
    origins: &mut Vec<RepeatFieldOrigin>,
    old_to_new: &HashMap<SymbolId, SymbolId>,
) {
    origins.retain_mut(|origin| {
        let (Some(&owner), Some(&entry), Some(&helper)) = (
            old_to_new.get(&origin.source_rule.owner),
            old_to_new.get(&origin.entry_helper()),
            old_to_new.get(&origin.helper),
        ) else {
            return false;
        };
        // Every symbol inside the item must have a successor too: a
        // partially mapped item would otherwise keep a stale pre-renumber
        // ID that can collide with an unrelated new symbol.
        if !item_symbols_mapped(&origin.item, old_to_new) {
            return false;
        }
        origin.source_rule.owner = owner;
        origin.entry_helper = entry;
        origin.helper = helper;
        crate::compiler_identity::remap_origin_symbol(&mut origin.item, old_to_new);
        true
    });
}

fn item_symbols_mapped(symbol: &Symbol, old_to_new: &HashMap<SymbolId, SymbolId>) -> bool {
    match symbol {
        Symbol::Terminal(id) | Symbol::NonTerminal(id) | Symbol::External(id) => {
            old_to_new.contains_key(id)
        }
        Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
            item_symbols_mapped(inner, old_to_new)
        }
        Symbol::Choice(symbols) | Symbol::Sequence(symbols) => {
            symbols.iter().all(|s| item_symbols_mapped(s, old_to_new))
        }
        Symbol::Epsilon => true,
    }
}
