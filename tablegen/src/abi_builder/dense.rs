//! The native module ABI can index single actions by state and column.
//! Keep every row starting with the first multi-action cell in the pair
//! stream, where repeated columns retain every branch and its order.

use super::AbiLanguageBuilder;
use crate::TableGenError;
use adze_glr_core::Action;
use adze_ir::{PrecedenceKind, StateId};
use proc_macro2::TokenStream;
use quote::quote;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct NativeActions {
    pub(super) states: usize,
    pub(super) cells: Vec<u16>,
    pub(super) records: Vec<TokenStream>,
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Record {
    Shift(u16),
    Reduce(u16),
    Accept,
    Recover,
    Error,
}

impl Record {
    fn tokens(self, width: u8) -> TokenStream {
        self.scored(width, 0)
    }

    fn scored(self, width: u8, dynamic: i8) -> TokenStream {
        let (tag, symbol) = match self {
            Self::Shift(state) => (quote!(Shift), state),
            Self::Reduce(rule) => (quote!(Reduce), rule),
            Self::Accept => (quote!(Accept), 0),
            Self::Recover => (quote!(Recover), 0),
            Self::Error => (quote!(Error), 0),
        };
        quote! {
            TSParseAction {
                action_type: ::adze::ts_format::TSActionTag::#tag as u8,
                extra: 0, child_count: #width, dynamic_precedence: #dynamic,
                symbol: #symbol,
            }
        }
    }
}

impl AbiLanguageBuilder<'_> {
    /// Nonzero scores by production. Rules that share a production without
    /// agreeing on a score have none in this layout.
    fn dynamic_precedences(&self) -> crate::Result<BTreeMap<u16, i8>> {
        let mut scores: BTreeMap<u16, Option<i16>> = BTreeMap::new();
        for (index, rule) in self.grammar.all_rules().enumerate() {
            let score = match rule.precedence {
                Some(PrecedenceKind::Dynamic(level)) => level,
                Some(PrecedenceKind::Static(_)) => 0,
                // Only a `StepPrecedences` score reaches the table this way.
                None => {
                    let scores = &self.parse_table.dynamic_prec_by_rule;
                    scores.get(index).copied().unwrap_or(0)
                }
            };
            scores
                .entry(rule.production_id.0)
                .and_modify(|known| *known = known.filter(|known| *known == score))
                .or_insert(Some(score));
        }
        scores
            .into_iter()
            .filter_map(|(production, score)| Some((production, score.filter(|s| *s != 0)?)))
            .map(|(production, score)| {
                let score = i8::try_from(score).map_err(|_| {
                    TableGenError::InvalidTable(format!(
                        "grammar '{}' production {production}: dynamic precedence {score} exceeds the native i8 domain",
                        self.grammar.name
                    ))
                })?;
                Ok((production, score))
            })
            .collect()
    }

    pub(super) fn generate_parse_actions(&self, embedded: bool) -> crate::Result<NativeActions> {
        let table = self.parse_table;
        let grammar = self.grammar;
        let widths = grammar
            .all_rules()
            .map(|rule| self.checked_rhs_len(rule))
            .collect::<crate::Result<Vec<_>>>()?;
        let mut scores = self.dynamic_precedences()?;
        let mut out = NativeActions::default();
        // The explicit uncompressed module path owns dense rows. Do not
        // reinterpret a supplied compressed stream, or turn an incomplete
        // hand-built table into a large rectangular allocation. A dense record
        // has no room for a score, so a scored grammar keeps the pair stream.
        if embedded
            && !self.pair_stream
            && self.compressed_tables.is_none()
            && !widths.is_empty()
            && scores.is_empty()
        {
            out.states = table
                .action_table
                .iter()
                .take(table.state_count)
                .take_while(|row| {
                    row.len() >= table.symbol_count
                        && row.iter().all(|cell| {
                            !cell.iter().any(|a| matches!(a, Action::Fork(_)))
                                && cell
                                    .iter()
                                    .filter(|a| !matches!(a, Action::Error))
                                    .take(2)
                                    .count()
                                    <= 1
                        })
                })
                .count();
        }
        if out.states == 0 {
            // A pair-stream reader gets its syntax from TS_RULES. Keep the
            // redundant child widths in the same order, even for sparse IDs.
            // Dynamic precedence is production metadata, so it is indexed by
            // production like the other metadata.
            for (id, width) in (0..=u16::MAX).zip(widths) {
                let score = scores.remove(&id).unwrap_or(0);
                out.records.push(Record::Reduce(id).scored(width, score));
            }
            for (production, score) in scores {
                let slot = usize::from(production);
                while out.records.len() < slot {
                    out.records.push(Record::Error.tokens(0));
                }
                out.records.push(Record::Error.scored(0, score));
            }
        } else {
            let mut indices = BTreeMap::new();
            for (state, row) in (0..=u16::MAX).zip(table.action_table.iter().take(out.states)) {
                let mut cells = vec![0u16; table.symbol_count];
                for (&symbol, &index) in &table.symbol_to_index {
                    let cell = cells.get_mut(index).ok_or_else(|| {
                        TableGenError::InvalidTable(format!(
                            "grammar '{}' state {state}: missing dense column {index}",
                            grammar.name
                        ))
                    })?;
                    let invalid = |reason: String| {
                        TableGenError::InvalidTable(format!(
                            "grammar '{}' state {state} column {index}: {reason}",
                            grammar.name
                        ))
                    };
                    if !crate::abi_limits::is_terminal(grammar, table, symbol) {
                        if let Some(target) = table.goto(StateId(state), symbol) {
                            if usize::from(target.0) >= table.state_count {
                                return Err(invalid(format!(
                                    "GOTO state {} is unavailable",
                                    target.0
                                )));
                            }
                            *cell = target.0;
                        }
                        continue;
                    }
                    let Some(action) = row
                        .get(index)
                        .and_then(|set| set.iter().find(|action| !matches!(action, Action::Error)))
                    else {
                        continue;
                    };
                    let (record, width) = match action {
                        Action::Shift(target)
                            if usize::from(target.0) < table.state_count
                                && (target.0 != 0
                                    || (state == 0 && grammar.extras.contains(&symbol))) =>
                        {
                            (Record::Shift(target.0), 0)
                        }
                        Action::Reduce(rule) => {
                            let width =
                                widths.get(usize::from(rule.0)).copied().ok_or_else(|| {
                                    invalid(format!("unknown reduction RuleId({})", rule.0))
                                })?;
                            (Record::Reduce(rule.0), width)
                        }
                        Action::Accept => (Record::Accept, 0),
                        Action::Recover => (Record::Recover, 0),
                        _ => return Err(invalid(format!("cannot encode dense action {action:?}"))),
                    };
                    *cell = if let Some(&id) = indices.get(&record) {
                        id
                    } else {
                        let id = u16::try_from(out.records.len() + 1).map_err(|_| {
                            invalid("more than 65535 distinct native actions".to_owned())
                        })?;
                        out.records.push(record.tokens(width));
                        indices.insert(record, id);
                        id
                    };
                }
                out.cells.extend(cells);
            }
            let last = u16::try_from(out.records.len())
                .map_err(|_| TableGenError::InvalidInput("dense action index overflow"))?;
            // Index zero is never dispatched. The versioned constructor also
            // makes a new uncompressed module require a compatible runtime.
            out.records
                .insert(0, quote!(::adze::__private::dense_action_header_v1(#last)));
        }
        // Legacy metadata consumers read the zero dynamic precedences in
        // production space. Gaps are real allocation, never valid action IDs.
        out.records.resize_with(
            out.records.len().max(self.calculate_production_count()),
            || Record::Error.tokens(0),
        );
        Ok(out)
    }
}
