#![cfg_attr(feature = "strict_docs", allow(missing_docs))]
//! Alternative table compression algorithms for action tables.

// Table compression algorithms for parse tables
use adze_glr_core::Action;
use adze_ir::StateId;
use std::collections::HashMap;

/// Compressed representation of action table
pub struct CompressedActionTable {
    /// Deduplicated rows of the action table.
    pub unique_rows: Vec<Vec<Vec<Action>>>,
    /// Mapping from state index to deduplicated row index.
    pub state_to_row: Vec<usize>,
}

/// Compressed representation of goto table
pub struct CompressedGotoTable {
    /// Sparse representation: only store non-None entries.
    pub entries: HashMap<(usize, usize), StateId>,
}

/// Compress action table using row deduplication
pub fn compress_action_table(table: &[Vec<Vec<Action>>]) -> CompressedActionTable {
    let mut row_map = HashMap::new();
    let mut unique_rows = Vec::new();
    let mut state_to_row = Vec::new();

    for row in table {
        let row_index = if let Some(&idx) = row_map.get(row) {
            idx
        } else {
            let idx = unique_rows.len();
            row_map.insert(row.clone(), idx);
            unique_rows.push(row.clone());
            idx
        };
        state_to_row.push(row_index);
    }

    CompressedActionTable {
        unique_rows,
        state_to_row,
    }
}

/// Return the first action in a deduplicated cell. An absent row, missing
/// column, invalid row mapping or empty cell yields an error action.
pub fn decompress_action(
    compressed: &CompressedActionTable,
    state: usize,
    symbol: usize,
) -> Action {
    compressed
        .state_to_row
        .get(state)
        .and_then(|&index| compressed.unique_rows.get(index))
        .and_then(|row| row.get(symbol))
        .and_then(|cell| cell.first())
        .cloned()
        .unwrap_or(Action::Error)
}

/// Compress goto table using sparse representation
pub fn compress_goto_table(table: &[Vec<Option<StateId>>]) -> CompressedGotoTable {
    let mut entries = HashMap::new();

    for (state_idx, row) in table.iter().enumerate() {
        for (symbol_idx, &goto) in row.iter().enumerate() {
            if let Some(target) = goto {
                entries.insert((state_idx, symbol_idx), target);
            }
        }
    }

    CompressedGotoTable { entries }
}

/// Decompress a single goto from compressed table
pub fn decompress_goto(
    compressed: &CompressedGotoTable,
    state: usize,
    symbol: usize,
) -> Option<StateId> {
    compressed.entries.get(&(state, symbol)).copied()
}

/// One occupancy bit per cell and a prefix count per 64-cell word.
/// A lookup needs one population count, regardless of the row number.
#[derive(Default)]
struct Occupancy {
    mask: u64,
    base: usize,
}

/// Keep the tag alongside its full-width ID. Syntax rule numbers and state
/// numbers can overlap, and either can use the entire u16 range.
enum PackedAction {
    Shift(StateId),
    Reduce(adze_ir::RuleId),
    Accept,
    Other,
}

/// Sparse representation of a single action per cell. The row boundaries
/// permit empty and unequal rows. A top-level recovery action continues to
/// read as an error. Explicit forks preserve their ordered actions verbatim.
pub struct BitPackedActionTable {
    offsets: Vec<usize>,
    words: Vec<Occupancy>,
    values: Vec<PackedAction>,
    other: HashMap<usize, Action>,
}

impl BitPackedActionTable {
    /// Pack occupied cells in row order, including their action kind.
    pub fn from_table(table: &[Vec<Action>]) -> Self {
        let mut offsets = vec![0];
        let mut words = Vec::new();
        let mut values = Vec::new();
        let mut other = HashMap::new();
        let mut word = Occupancy::default();
        let mut cell = 0usize;

        for row in table {
            for action in row {
                if cell != 0 && cell.is_multiple_of(64) {
                    words.push(word);
                    word = Occupancy {
                        mask: 0,
                        base: values.len(),
                    };
                }
                let bit = 1u64 << (cell % 64);
                cell += 1;
                let value = match action {
                    Action::Error | Action::Recover => continue,
                    Action::Shift(state) => PackedAction::Shift(*state),
                    Action::Reduce(rule) => PackedAction::Reduce(*rule),
                    Action::Accept => PackedAction::Accept,
                    // Keep variable-size forks out of the common payload.
                    // This also preserves future action kinds losslessly.
                    action => {
                        other.insert(values.len(), action.clone());
                        PackedAction::Other
                    }
                };
                word.mask |= bit;
                values.push(value);
            }
            offsets.push(cell);
        }
        if cell != 0 {
            words.push(word);
        }
        Self {
            offsets,
            words,
            values,
            other,
        }
    }

    /// Read a cell. Absent rows and out-of-row columns return an error
    /// action, including when a later row starts at that linear offset.
    pub fn decompress(&self, state: usize, symbol: usize) -> Action {
        let Some(&[start, end, ..]) = self.offsets.get(state..) else {
            return Action::Error;
        };
        let Some(cell) = start.checked_add(symbol).filter(|&cell| cell < end) else {
            return Action::Error;
        };
        let Some(word) = self.words.get(cell / 64) else {
            return Action::Error;
        };
        let bit = 1u64 << (cell % 64);
        if word.mask & bit == 0 {
            return Action::Error;
        }
        // Count only occupied cells strictly before this bit in its word.
        let index = word.base + (word.mask & (bit - 1)).count_ones() as usize;
        match self.values.get(index) {
            Some(PackedAction::Shift(state)) => Action::Shift(*state),
            Some(PackedAction::Reduce(rule)) => Action::Reduce(*rule),
            Some(PackedAction::Accept) => Action::Accept,
            Some(PackedAction::Other) => self.other.get(&index).cloned().unwrap_or(Action::Error),
            None => Action::Error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_row_deduplication() {
        // Create a table with duplicate rows
        let table = vec![
            vec![vec![Action::Error], vec![Action::Shift(StateId(1))]],
            vec![vec![Action::Error], vec![Action::Shift(StateId(1))]], // Duplicate
            vec![
                vec![Action::Reduce(adze_ir::RuleId(0))],
                vec![Action::Error],
            ],
        ];

        let compressed = compress_action_table(&table);

        // Should have only 2 unique rows
        assert_eq!(compressed.unique_rows.len(), 2);

        // Verify decompression
        assert_eq!(decompress_action(&compressed, 0, 0), Action::Error);
        assert_eq!(
            decompress_action(&compressed, 0, 1),
            Action::Shift(StateId(1))
        );
        assert_eq!(decompress_action(&compressed, 1, 0), Action::Error);
        assert_eq!(
            decompress_action(&compressed, 1, 1),
            Action::Shift(StateId(1))
        );
        assert_eq!(
            decompress_action(&compressed, 2, 0),
            Action::Reduce(adze_ir::RuleId(0))
        );
    }

    #[test]
    fn test_sparse_goto_compression() {
        // Create a sparse goto table
        let table = vec![
            vec![None, Some(StateId(1)), None],
            vec![Some(StateId(2)), None, None],
            vec![None, None, Some(StateId(3))],
        ];

        let compressed = compress_goto_table(&table);

        // Should have only 3 entries
        assert_eq!(compressed.entries.len(), 3);

        // Verify decompression
        assert_eq!(decompress_goto(&compressed, 0, 0), None);
        assert_eq!(decompress_goto(&compressed, 0, 1), Some(StateId(1)));
        assert_eq!(decompress_goto(&compressed, 1, 0), Some(StateId(2)));
        assert_eq!(decompress_goto(&compressed, 2, 2), Some(StateId(3)));
    }

    #[test]
    fn compress_action_table_empty_input_yields_empty_output() {
        let table: Vec<Vec<Vec<Action>>> = Vec::new();
        let compressed = compress_action_table(&table);
        assert!(compressed.unique_rows.is_empty());
        assert!(compressed.state_to_row.is_empty());
    }

    #[test]
    fn compress_action_table_all_distinct_rows_preserved() {
        let table = vec![
            vec![vec![Action::Shift(StateId(1))]],
            vec![vec![Action::Reduce(adze_ir::RuleId(0))]],
            vec![vec![Action::Accept]],
        ];
        let compressed = compress_action_table(&table);
        assert_eq!(compressed.unique_rows.len(), 3);
        assert_eq!(compressed.state_to_row, vec![0, 1, 2]);
    }

    #[test]
    fn decompress_action_returns_error_for_empty_cell() {
        let table = vec![vec![Vec::<Action>::new()]];
        let compressed = compress_action_table(&table);
        assert_eq!(decompress_action(&compressed, 0, 0), Action::Error);
    }

    #[test]
    fn compress_goto_table_empty_input_yields_empty_entries() {
        let table: Vec<Vec<Option<StateId>>> = Vec::new();
        let compressed = compress_goto_table(&table);
        assert!(compressed.entries.is_empty());
        assert_eq!(decompress_goto(&compressed, 0, 0), None);
    }

    #[test]
    fn compress_goto_table_all_none_entries_yields_no_storage() {
        let table = vec![vec![None, None], vec![None, None]];
        let compressed = compress_goto_table(&table);
        assert!(compressed.entries.is_empty());
        assert_eq!(decompress_goto(&compressed, 0, 0), None);
        assert_eq!(decompress_goto(&compressed, 1, 1), None);
    }

    #[test]
    fn decompress_goto_missing_entry_returns_none() {
        let table = vec![vec![Some(StateId(5)), None]];
        let compressed = compress_goto_table(&table);
        // Position present
        assert_eq!(decompress_goto(&compressed, 0, 0), Some(StateId(5)));
        // Position absent (no entry recorded)
        assert_eq!(decompress_goto(&compressed, 0, 1), None);
        // Out-of-table coordinates
        assert_eq!(decompress_goto(&compressed, 9, 9), None);
    }

    #[test]
    fn bit_packed_table_decompresses_error_cells() {
        let table = vec![vec![Action::Error, Action::Error]];
        let packed = BitPackedActionTable::from_table(&table);
        assert_eq!(packed.decompress(0, 0), Action::Error);
        assert_eq!(packed.decompress(0, 1), Action::Error);
    }

    #[test]
    fn bit_packed_table_decompresses_fork_cell() {
        let inner = vec![
            Action::Shift(StateId(3)),
            Action::Reduce(adze_ir::RuleId(1)),
        ];
        let table = vec![vec![Action::Error, Action::Fork(inner.clone())]];
        let packed = BitPackedActionTable::from_table(&table);
        match packed.decompress(0, 1) {
            Action::Fork(actions) => assert_eq!(actions, inner),
            other => panic!("expected Fork, got {:?}", other),
        }
    }

    #[test]
    fn bit_packed_empty_table_has_no_cells() {
        let table: Vec<Vec<Action>> = Vec::new();
        let packed = BitPackedActionTable::from_table(&table);
        assert_eq!(packed.decompress(0, 0), Action::Error);
        assert_eq!(packed.decompress(usize::MAX, usize::MAX), Action::Error);
    }
}
