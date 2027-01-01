//! One way to read a parse table, however its cells are stored.
//!
//! [`ParseTable`] has a list for every cell, which is easy to build and change.
//! A large language has millions of cells, nearly all of them empty or equal to
//! others, so a decoded language keeps its cells in [`PackedCells`] instead.

use crate::{Action, ParseTable, StateId, SymbolId};
use std::any::Any;
use std::collections::HashMap;
use std::ops::Deref;
use std::sync::OnceLock;

/// The ACTION and GOTO cells of a table whose symbol IDs are its columns.
///
/// Columns hold the terminals first and then the nonterminals.
#[derive(Debug, Default)]
pub struct PackedCells {
    terminals: usize,
    nonterminals: usize,
    states: usize,
    /// For each state and terminal, the number of its list of actions.
    cells: Vec<u16>,
    /// Where each list starts in `actions`, and where the last one ends. The
    /// first list is empty.
    starts: Vec<u32>,
    actions: Vec<Action>,
    /// For each state, the number of its row in `gotos`. Many states share one.
    goto_rows: Vec<u16>,
    gotos: Vec<StateId>,
    known_lists: HashMap<Vec<Action>, u16>,
    known_rows: HashMap<Vec<(u16, StateId)>, u16>,
}

impl PackedCells {
    /// Cells for a table without states yet. [`Self::push_state`] adds them.
    pub fn new(terminals: usize, nonterminals: usize, states: usize) -> Self {
        Self {
            terminals,
            nonterminals,
            cells: Vec::with_capacity(states.saturating_mul(terminals)),
            goto_rows: Vec::with_capacity(states),
            starts: vec![0, 0],
            ..Self::default()
        }
    }

    /// The number that stands for `actions` in [`Self::push_state`]. `None` if
    /// there are more different lists than numbers.
    pub fn list(&mut self, actions: &[Action]) -> Option<u16> {
        if actions.is_empty() {
            return Some(0);
        }
        if let Some(&known) = self.known_lists.get(actions) {
            return Some(known);
        }
        let number = u16::try_from(self.starts.len().checked_sub(1)?).ok()?;
        self.actions.extend_from_slice(actions);
        self.starts.push(u32::try_from(self.actions.len()).ok()?);
        self.known_lists.insert(actions.to_vec(), number);
        Some(number)
    }

    /// Add the next state. `row` has the list of each terminal, and `gotos` the
    /// targets by nonterminal, where the first one is zero.
    pub fn push_state(&mut self, row: &[u16], gotos: &[(u16, StateId)]) -> Option<()> {
        if row.len() != self.terminals {
            return None;
        }
        let goto_row = match self.known_rows.get(gotos) {
            Some(&known) => known,
            None => {
                let number = u16::try_from(self.known_rows.len()).ok()?;
                let start = self.gotos.len();
                self.gotos.resize(start + self.nonterminals, StateId(0));
                for &(nonterminal, target) in gotos {
                    *self.gotos.get_mut(start + usize::from(nonterminal))? = target;
                }
                self.known_rows.insert(gotos.to_vec(), number);
                number
            }
        };
        self.cells.extend_from_slice(row);
        self.goto_rows.push(goto_row);
        self.states += 1;
        Some(())
    }

    /// Replace the actions of one cell.
    pub fn set(&mut self, state: StateId, terminal: usize, actions: &[Action]) -> Option<()> {
        let list = self.list(actions)?;
        let place = self.place(state, terminal)?;
        *self.cells.get_mut(place)? = list;
        Some(())
    }

    /// Free what only building needs.
    pub fn finish(&mut self) {
        self.known_lists = HashMap::new();
        self.known_rows = HashMap::new();
        self.starts.shrink_to_fit();
        self.actions.shrink_to_fit();
        self.gotos.shrink_to_fit();
    }

    /// Every different list of actions that a cell has had.
    pub fn lists(&self) -> impl Iterator<Item = &[Action]> {
        (self.starts.windows(2)).filter_map(|part| {
            self.actions
                .get(*part.first()? as usize..*part.last()? as usize)
        })
    }

    fn place(&self, state: StateId, terminal: usize) -> Option<usize> {
        let state = usize::from(state.0);
        (terminal < self.terminals && state < self.states)
            .then(|| state * self.terminals + terminal)
    }

    /// The actions of a list.
    #[inline]
    pub fn actions_of(&self, list: u16) -> &[Action] {
        let list = usize::from(list);
        let part = match self.starts.get(list..list + 2) {
            Some(&[start, end]) => start as usize..end as usize,
            _ => return &[],
        };
        self.actions.get(part).unwrap_or_default()
    }

    #[inline]
    fn cell(&self, state: StateId, terminal: usize) -> &[Action] {
        let list = self
            .place(state, terminal)
            .and_then(|place| self.cells.get(place));
        match list {
            None | Some(0) => &[],
            Some(&list) => self.actions_of(list),
        }
    }

    #[inline]
    fn goto(&self, state: StateId, symbol: SymbolId) -> Option<StateId> {
        let nonterminal = usize::from(symbol.0).checked_sub(self.terminals)?;
        if nonterminal >= self.nonterminals {
            return None;
        }
        let row = usize::from(*self.goto_rows.get(usize::from(state.0))?);
        let target = *self.gotos.get(row * self.nonterminals + nonterminal)?;
        (target.0 != u16::MAX).then_some(target)
    }
}

/// What the user of a table found out about it, for the next use.
///
/// It must depend on nothing but that table and its language.
#[derive(Debug, Default)]
pub struct Notes(OnceLock<Box<dyn Any + Send + Sync>>);

impl Notes {
    /// The kept value. The first call finds it, and other threads wait for that.
    /// `None` if a value of another type is kept.
    pub fn get_or_init<T: Any + Send + Sync>(&self, find: impl FnOnce() -> T) -> Option<&T> {
        self.0.get_or_init(|| Box::new(find())).downcast_ref()
    }
}

/// A parse table and the place of its cells.
///
/// It stands for the [`ParseTable`] in everything else. Read cells only through
/// the methods here, because that table has none if they are packed.
#[derive(Debug, Clone, Copy)]
pub struct Tables<'t> {
    table: &'t ParseTable,
    packed: Option<&'t PackedCells>,
    notes: Option<&'t Notes>,
}

impl<'t> From<&'t ParseTable> for Tables<'t> {
    fn from(table: &'t ParseTable) -> Self {
        Self {
            table,
            packed: None,
            notes: None,
        }
    }
}

impl Deref for Tables<'_> {
    type Target = ParseTable;

    #[inline]
    fn deref(&self) -> &ParseTable {
        self.table
    }
}

impl<'t> Tables<'t> {
    /// `table` with the cells of `packed` in place of its own.
    pub fn packed(table: &'t ParseTable, packed: &'t PackedCells) -> Self {
        Self {
            table,
            packed: Some(packed),
            notes: None,
        }
    }

    /// The same table with a place for what its users find out about it.
    pub fn with_notes(self, notes: &'t Notes) -> Self {
        Self {
            notes: Some(notes),
            ..self
        }
    }

    /// The place from [`Self::with_notes`].
    pub fn notes(self) -> Option<&'t Notes> {
        self.notes
    }

    /// The table, whose own cells may be missing.
    #[inline]
    pub fn table(self) -> &'t ParseTable {
        self.table
    }

    /// See [`ParseTable::actions`].
    #[inline]
    pub fn actions(self, state: StateId, symbol: SymbolId) -> &'t [Action] {
        match self.packed {
            Some(packed) => packed.cell(state, usize::from(symbol.0)),
            None => self.table.actions(state, symbol),
        }
    }

    /// See [`ParseTable::goto`].
    #[inline]
    pub fn goto(self, state: StateId, symbol: SymbolId) -> Option<StateId> {
        match self.packed {
            Some(packed) => packed.goto(state, symbol),
            None => self.table.goto(state, symbol),
        }
    }

    /// The actions of a state by column. `None` if there is no such state.
    pub fn cells(self, state: StateId) -> Option<impl Iterator<Item = &'t [Action]>> {
        let own = self.table.action_table.get(usize::from(state.0));
        let columns = match self.packed {
            Some(packed) => (usize::from(state.0) < packed.states).then_some(packed.terminals),
            None => own.map(Vec::len),
        }?;
        Some((0..columns).map(move |column| self.cell(state, column)))
    }

    /// The actions of a state in one column.
    #[inline]
    pub fn cell(self, state: StateId, column: usize) -> &'t [Action] {
        match self.packed {
            Some(packed) => packed.cell(state, column),
            None => {
                let row = self.table.action_table.get(usize::from(state.0));
                let cell = row.and_then(|row| row.get(column));
                cell.map(Vec::as_slice).unwrap_or_default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_without_rows_has_no_actions() {
        let table = ParseTable {
            state_count: 2,
            ..ParseTable::default()
        };
        assert!(table.actions(StateId(1), SymbolId(1)).is_empty());
        assert_eq!(table.goto(StateId(1), SymbolId(1)), None);
    }

    #[test]
    fn equal_lists_and_rows_are_kept_once() {
        let shift = [Action::Shift(StateId(1))];
        let mut cells = PackedCells::new(2, 1, 2);
        let list = cells.list(&shift).unwrap();
        assert_eq!(cells.list(&shift), Some(list));
        assert_eq!(cells.list(&[]), Some(0));
        for _ in 0..2 {
            cells.push_state(&[0, list], &[(0, StateId(1))]).unwrap();
        }
        assert_eq!(cells.actions.len(), 1);
        assert_eq!(cells.gotos.len(), 1);
        assert_eq!(cells.push_state(&[0], &[]), None);
        cells
            .set(StateId(1), 0, &[Action::Accept])
            .expect("a cell of the table");
        assert_eq!(cells.cell(StateId(0), 0), []);
        assert_eq!(cells.cell(StateId(1), 0), [Action::Accept]);
        assert_eq!(cells.cell(StateId(1), 1), shift);
        assert_eq!(cells.set(StateId(2), 0, &shift), None);
        assert_eq!(cells.cell(StateId(0), 2), []);
        assert_eq!(cells.goto(StateId(1), SymbolId(2)), Some(StateId(1)));
        assert_eq!(cells.goto(StateId(1), SymbolId(1)), None);
    }

    #[test]
    fn a_table_with_too_many_lists_is_refused() {
        let mut cells = PackedCells::new(1, 0, 1);
        let mut shifts = (0..=u16::MAX).map(|state| [Action::Shift(StateId(state))]);
        assert!(shifts.any(|list| cells.list(&list).is_none()));
    }
}
