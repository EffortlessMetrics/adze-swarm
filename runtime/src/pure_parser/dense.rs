//! Checked native indexed cells. The older raw LR tables use packed action
//! words, and the legacy decoder can read a foreign array of action records.
//! Neither may be guessed from a rule's shape or a metadata slot.

use super::TSLanguage;
#[cfg(feature = "pure-rust")]
use super::TSParseAction;
use crate::ts_format::TSActionTag;
use adze_glr_core::Action;
use adze_ir::{RuleId, StateId};

// Slot zero never dispatches. Reserve a non-action tag there, distinct
// from every TSActionTag, so existing raw tables retain their layout.
const INDEX_HEADER: u8 = u8::MAX;

/// Header for a generated native indexed action array. The last referenced
/// record can precede trailing zero-precedence padding for metadata readers.
#[cfg(feature = "pure-rust")]
#[doc(hidden)]
pub const fn dense_action_header_v1(last: u16) -> TSParseAction {
    TSParseAction {
        action_type: INDEX_HEADER,
        extra: 1,
        child_count: 0,
        dynamic_precedence: 0,
        symbol: last,
    }
}

impl TSLanguage {
    /// Only an untagged language may use the legacy interpretation.
    /// An invalid entry in a recognized layout always yields Error.
    pub(crate) fn native_dense_action(&self, index: u16) -> Option<Action> {
        if self.production_id_count == 0 || self.parse_actions.is_null() {
            return None;
        }
        // SAFETY: Native rule metadata requires at least production_id_count
        // readable parse_actions records. The zero count is excluded above.
        let header = unsafe { *self.parse_actions };
        if header.action_type != INDEX_HEADER {
            return None;
        }
        if header.extra != 1
            || header.child_count != 0
            || header.dynamic_precedence != 0
            || self.rules.is_null()
            || self.rule_count == 0
            || self.production_id_map.is_null()
            || index == 0
            || index > header.symbol
        {
            return Some(Action::Error);
        }
        // SAFETY: The generated v1 header advertises the last live action
        // index. Its immutable allocation includes index zero and this entry.
        let raw = unsafe { *self.parse_actions.add(usize::from(index)) };
        if raw.extra != 0
            || raw.dynamic_precedence != 0
            || (raw.action_type != TSActionTag::Reduce as u8 && raw.child_count != 0)
        {
            return Some(Action::Error);
        }
        let result = match raw.action_type {
            tag if tag == TSActionTag::Shift as u8 && u32::from(raw.symbol) < self.state_count => {
                Action::Shift(StateId(raw.symbol))
            }
            tag if tag == TSActionTag::Reduce as u8 => {
                let id = usize::from(raw.symbol);
                if self.production_for_rule(id).is_none() {
                    return Some(Action::Error);
                }
                // SAFETY: The checked relation establishes id < rule_count,
                // the allocation length for this non-null rules array.
                let rule = unsafe { *self.rules.add(id) };
                if rule.rhs_len != raw.child_count
                    || rule.lhs < self.terminal_columns()
                    || u32::from(rule.lhs) >= self.symbol_count
                {
                    return Some(Action::Error);
                }
                Action::Reduce(RuleId(raw.symbol))
            }
            tag if tag == TSActionTag::Accept as u8 && raw.symbol == 0 => Action::Accept,
            tag if tag == TSActionTag::Recover as u8 && raw.symbol == 0 => Action::Recover,
            _ => Action::Error,
        };
        Some(result)
    }
}
