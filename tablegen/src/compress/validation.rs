//! Validate complete rows against the automaton passed to the public checker.
//! The caller has already checked row counts, offsets and entry bounds.

use super::{CompressedGotoEntry, CompressedTables, abi_leaf_actions, validate_abi_cell};
use crate::{Result, TableGenError};
use adze_glr_core::{Action, ParseTable};

impl CompressedTables {
    pub(super) fn check_row_contents(&self, source: &ParseTable) -> Result<()> {
        for (state, (actions, gotos)) in source
            .action_table
            .iter()
            .zip(&source.goto_table)
            .enumerate()
        {
            let range =
                |offsets: &[u16]| usize::from(offsets[state])..usize::from(offsets[state + 1]);
            if !matches!(self.action_table.default_actions[state], Action::Error) {
                return Err(TableGenError::Compression(format!(
                    "action row {state} must use the explicit-action default Error"
                )));
            }
            // The compressor preserves cell and alternative order and emits
            // syntax RuleIds. Equal production metadata cannot replace a rule.
            let mut entries = self.action_table.data[range(&self.action_table.row_offsets)].iter();
            for (column, cell) in actions.iter().enumerate() {
                if cell.is_empty() {
                    continue;
                }
                validate_abi_cell(cell)?;
                for expected in abi_leaf_actions(cell) {
                    if !entries.next().is_some_and(|entry| {
                        usize::from(entry.symbol) == column && entry.action == expected
                    }) {
                        return Err(TableGenError::Compression(format!(
                            "action row {state} differs from the source at column {column}"
                        )));
                    }
                }
            }
            if entries.next().is_some() {
                return Err(TableGenError::Compression(format!(
                    "action row {state} has trailing entries"
                )));
            }

            // Advance over the existing storage row. Direct symbol and
            // mapped GOTO layouts can have different widths. Never allocate
            // an expanded row from caller-provided run lengths.
            let mut remaining = gotos.as_slice();
            for entry in &self.goto_table.data[range(&self.goto_table.row_offsets)] {
                let (target, count) = match *entry {
                    CompressedGotoEntry::Single(id) => (id, 1),
                    CompressedGotoEntry::RunLength { state, count } => (state, usize::from(count)),
                };
                let Some((run, tail)) = remaining.split_at_checked(count) else {
                    return Err(TableGenError::Compression(format!(
                        "goto row {state} exceeds its source width {}",
                        gotos.len()
                    )));
                };
                if let Some(index) = run.iter().position(|value| value.0 != target) {
                    return Err(TableGenError::Compression(format!(
                        "goto row {state} differs from the source at column {}",
                        gotos.len() - remaining.len() + index
                    )));
                }
                remaining = tail;
            }
            if !remaining.is_empty() {
                return Err(TableGenError::Compression(format!(
                    "goto row {state} is missing {} of {} cells",
                    remaining.len(),
                    gotos.len()
                )));
            }
        }
        Ok(())
    }
}
