//! Allocation-time coordinates for direct explicit-IR `field(Repeat(atom))` sites.

use crate::{FieldId, SourceRuleId, Symbol, SymbolId};
use serde::{Deserialize, Serialize};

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
    pub(super) helper: SymbolId,
    pub(super) item: Symbol,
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
    /// Helper actually allocated at this site.
    pub fn helper(&self) -> SymbolId {
        self.helper
    }
    /// Opaque item, preserving terminal/nonterminal/external identity.
    pub fn item(&self) -> &Symbol {
        &self.item
    }
    /// Local ordinal of the emitted recursive helper alternative.
    pub fn recursive_alternative(&self) -> usize {
        self.recursive_alternative
    }
    /// Local ordinal of the emitted zero-occurrence helper alternative.
    pub fn empty_alternative(&self) -> usize {
        self.empty_alternative
    }
    /// Remap retained identities after symbol renumbering; returns false when
    /// the owner or helper has no replacement (the record must be dropped).
    pub(crate) fn remap_symbols(
        &mut self,
        mapping: &std::collections::HashMap<SymbolId, SymbolId>,
    ) -> bool {
        let (Some(&owner), Some(&helper)) = (
            mapping.get(&self.source_rule.owner),
            mapping.get(&self.helper),
        ) else {
            return false;
        };
        self.source_rule.owner = owner;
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
