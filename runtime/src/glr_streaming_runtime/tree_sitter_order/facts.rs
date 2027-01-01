//! What the replay asks of a parse table and no input changes.
//!
//! A short text takes less time than finding these facts, so the table of a
//! decoded language keeps them.

use super::{PrimaryStates, rivals};
use crate::glr_streaming_runtime::ExtraReader;
use crate::pure_parser::TSLanguage;
use adze_glr_core::tables::Tables;
use adze_glr_core::{LexMode, SymbolMetadata};
use adze_ir::{RuleId, StateId, SymbolId};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

#[derive(Debug)]
pub(super) struct Facts {
    /// `ParseTable::symbol_to_index` as a list. `usize::MAX` stands for none.
    pub(super) columns: Vec<usize>,
    /// The states behind each primary state, itself included, where there are
    /// several. `twin_ends` says where each one's part of the list ends.
    pub(super) twins: Vec<StateId>,
    pub(super) twin_ends: Vec<usize>,
    /// For each rule that only gives its one part another hidden name in
    /// Tree-sitter, the rule that does so.
    pub(super) units: Vec<Option<RuleId>>,
    /// The rule of each state that Tree-sitter's tables leave out, once a stack
    /// has asked for it.
    pub(super) skipped: Vec<OnceLock<Option<RuleId>>>,
    /// Place of each rule's left side in the grammar, by symbol.
    pub(super) places: Vec<Option<usize>>,
    /// The left sides in that order.
    pub(super) names: Vec<SymbolId>,
    /// Whether each rule adds an element to a repetition. Adze reads `r: r x`
    /// there, after `r: x` for the first element. Tree-sitter reduces every
    /// element by `r: x`, and then joins two parts by `r: r r`. The replay does
    /// the same, because stacks can meet in between.
    pub(super) continues: Vec<bool>,
    /// Whether another rule for the same name has as many parts but gives them
    /// other names. Where a part has one alias everywhere, Tree-sitter keeps
    /// the alias out of its rules, so one of its states can stand for both.
    pub(super) rivals: Vec<bool>,
    /// A rule of each repetition that adds an element.
    pub(super) repetitions: HashMap<SymbolId, RuleId>,
    /// The modes of the lexer alone, each one once.
    pub(super) modes: Vec<LexMode>,
    /// Which symbols are fixed texts.
    pub(super) texts: Vec<bool>,
    /// Fixed texts that begin like a word.
    pub(super) keywords: Vec<SymbolId>,
}

impl Facts {
    /// The facts that `table` keeps, or new ones if it keeps none.
    pub(super) fn of(
        language: &'static TSLanguage,
        table: Tables<'_>,
        primary: PrimaryStates,
    ) -> Arc<Self> {
        let find = || Arc::new(Self::find(language, table, primary));
        match table.notes() {
            Some(notes) => notes.get_or_init(find).cloned().unwrap_or_else(find),
            None => find(),
        }
    }

    fn find(language: &'static TSLanguage, table: Tables<'_>, primary: PrimaryStates) -> Self {
        let rules = 0..table.rules.len();
        let continues = rules.clone().map(|rule| language.continues(rule));
        // Tree-sitter has the rule for the first element of a repetition in
        // place of the one that adds an element.
        let units = rules.map(|rule| {
            let own = rule - usize::from(language.continues(rule));
            let own = own.try_into().map(RuleId).ok()?;
            language.is_unit(own.0.into()).then_some(own)
        });
        // Where an extra has parts, each state can also shift the token that
        // opens one, so Tree-sitter leaves out no state.
        let reader = ExtraReader::new(language);
        let parts = (table.extras.iter()).any(|extra| reader.opens(extra.0));
        let units = if parts { Vec::new() } else { units.collect() };
        let modes: BTreeSet<_> = table.lex_modes.iter().map(|mode| mode.lex_state).collect();
        let fixed = (table.symbol_metadata.iter()).filter(is_text);
        let mut texts = vec![false; language.symbol_count as usize];
        for symbol in fixed.clone() {
            if let Some(text) = texts.get_mut(usize::from(symbol.symbol_id.0)) {
                *text = true;
            }
        }
        let keywords = fixed
            .filter(|symbol| symbol.name.starts_with(char::is_alphabetic))
            .map(|symbol| symbol.symbol_id);
        Self {
            modes: modes.into_iter().map(plain_mode).collect(),
            keywords: keywords.collect(),
            texts,
            ..Self::of_rules(table, primary, units, continues.collect())
        }
    }

    /// The facts that need no language.
    pub(super) fn of_rules(
        table: Tables<'_>,
        primary: PrimaryStates,
        units: Vec<Option<RuleId>>,
        continues: Vec<bool>,
    ) -> Self {
        let mut later: Vec<(u16, u16)> = (0u16..)
            .zip(primary.first)
            .filter(|&(state, &first)| state != first)
            .map(|(state, &first)| (first, state))
            .collect();
        later.sort_unstable();
        let mut later = later.into_iter().peekable();
        let mut twins = Vec::with_capacity(2 * later.len());
        let mut twin_ends = Vec::with_capacity(primary.first.len());
        for state in 0..primary.first.len() {
            let is_first = |pair: &(u16, u16)| usize::from(pair.0) == state;
            if let Some(&(first, _)) = later.peek().filter(|pair| is_first(pair)) {
                twins.push(StateId(first));
            }
            while let Some((_, twin)) = later.next_if(is_first) {
                twins.push(StateId(twin));
            }
            twin_ends.push(twins.len());
        }
        let last = table.symbol_to_index.keys().map(|symbol| symbol.0).max();
        let mut columns = vec![usize::MAX; last.map_or(0, |last| usize::from(last) + 1)];
        for (symbol, column) in &table.symbol_to_index {
            if let Some(known) = columns.get_mut(usize::from(symbol.0)) {
                *known = *column;
            }
        }
        let mut places = Vec::new();
        let mut names = Vec::new();
        for rule in &table.rules {
            let symbol = usize::from(rule.lhs.0);
            if places.len() <= symbol {
                places.resize(symbol + 1, None);
            }
            if let Some(place @ None) = places.get_mut(symbol) {
                *place = Some(names.len());
                names.push(rule.lhs);
            }
        }
        let rules = (0u16..).zip(&table.rules).zip(&continues);
        let repetitions = rules
            .filter(|(_, continues)| **continues)
            .map(|((rule, syntax), _)| (syntax.lhs, RuleId(rule)))
            .collect();
        Self {
            columns,
            twins,
            twin_ends,
            units,
            skipped: (primary.first.iter()).map(|_| OnceLock::new()).collect(),
            places,
            names,
            continues,
            rivals: rivals(table.table()),
            repetitions,
            modes: Vec::new(),
            texts: Vec::new(),
            keywords: Vec::new(),
        }
    }
}

/// A mode of the lexer alone.
pub(super) fn plain_mode(lex_state: u16) -> LexMode {
    LexMode {
        lex_state,
        external_lex_state: 0,
    }
}

fn is_text(symbol: &&SymbolMetadata) -> bool {
    symbol.is_visible && !symbol.is_named
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::decode_parse_table;
    use crate::pure_parser::work_budget_tests::eof_unwind_language;
    use adze_glr_core::tables::Notes;

    #[test]
    fn a_table_with_notes_keeps_its_facts() {
        let language = eof_unwind_language();
        let (table, notes) = (decode_parse_table(language), Notes::default());
        let first: Vec<u16> = (0..).take(table.state_count).collect();
        let primary = PrimaryStates {
            first: first.leak(),
            counted: &[],
        };
        let kept = Tables::from(&table).with_notes(&notes);
        let facts = std::thread::scope(|scope| {
            let workers = [(); 4].map(|()| scope.spawn(|| Facts::of(language, kept, primary)));
            workers.map(|worker| worker.join().unwrap())
        });
        assert!(facts.iter().all(|other| Arc::ptr_eq(other, &facts[0])));
        let fresh = Facts::of(language, (&table).into(), primary);
        assert!(!Arc::ptr_eq(&fresh, &facts[0]));
        assert_eq!(fresh.columns, facts[0].columns);
        assert_eq!(fresh.names, facts[0].names);
    }
}
