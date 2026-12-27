use crate::{Action, ActionCell};

pub(super) fn normalize_action_table(action_table: &mut Vec<Vec<ActionCell>>) {
    for row in action_table.iter_mut() {
        for cell in row.iter_mut() {
            normalize_action_cell(cell);
        }
    }
}

fn normalize_action_cell(cell: &mut ActionCell) {
    for action in cell.iter_mut() {
        normalize_action(action);
    }
    cell.sort_by_key(action_sort_key);
    cell.dedup();
}

pub(crate) fn normalize_action(action: &mut Action) {
    if let Action::Fork(inner) = action {
        for inner_action in inner.iter_mut() {
            normalize_action(inner_action);
        }
        inner.sort_by_key(action_sort_key);
        inner.dedup();
    }
}

fn action_sort_key(action: &Action) -> (u8, u16, u16, u16) {
    match action {
        Action::Shift(s) => (0, s.0, 0, 0),
        Action::Reduce(r) => (1, r.0, 0, 0),
        Action::Accept => (2, 0, 0, 0),
        Action::Error => (3, 0, 0, 0),
        Action::Recover => (4, 0, 0, 0),
        Action::Fork(inner) => {
            let first = inner.first().map(action_sort_key).unwrap_or((0, 0, 0, 0));
            (5, first.1, first.2, inner.len() as u16)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::{RuleId, StateId};

    #[test]
    fn normalize_action_leaves_shift_unchanged() {
        let mut action = Action::Shift(StateId(7));
        normalize_action(&mut action);
        assert_eq!(action, Action::Shift(StateId(7)));
    }

    #[test]
    fn normalize_action_leaves_reduce_unchanged() {
        let mut action = Action::Reduce(RuleId(3));
        normalize_action(&mut action);
        assert_eq!(action, Action::Reduce(RuleId(3)));
    }

    #[test]
    fn normalize_action_leaves_accept_error_recover_unchanged() {
        let mut accept = Action::Accept;
        normalize_action(&mut accept);
        assert_eq!(accept, Action::Accept);

        let mut error = Action::Error;
        normalize_action(&mut error);
        assert_eq!(error, Action::Error);

        let mut recover = Action::Recover;
        normalize_action(&mut recover);
        assert_eq!(recover, Action::Recover);
    }

    #[test]
    fn normalize_action_sorts_fork_contents() {
        // Sort key tier order: Shift(0) < Reduce(1) < Accept(2) < Error(3) < Recover(4) < Fork(5)
        let mut action = Action::Fork(vec![
            Action::Recover,
            Action::Accept,
            Action::Reduce(RuleId(2)),
            Action::Shift(StateId(5)),
            Action::Error,
        ]);
        normalize_action(&mut action);
        assert_eq!(
            action,
            Action::Fork(vec![
                Action::Shift(StateId(5)),
                Action::Reduce(RuleId(2)),
                Action::Accept,
                Action::Error,
                Action::Recover,
            ])
        );
    }

    #[test]
    fn normalize_action_sorts_within_same_tier_by_id() {
        let mut action = Action::Fork(vec![
            Action::Shift(StateId(10)),
            Action::Shift(StateId(3)),
            Action::Shift(StateId(7)),
        ]);
        normalize_action(&mut action);
        assert_eq!(
            action,
            Action::Fork(vec![
                Action::Shift(StateId(3)),
                Action::Shift(StateId(7)),
                Action::Shift(StateId(10)),
            ])
        );
    }

    #[test]
    fn normalize_action_dedups_fork_contents() {
        let mut action = Action::Fork(vec![
            Action::Shift(StateId(1)),
            Action::Shift(StateId(1)),
            Action::Reduce(RuleId(2)),
            Action::Reduce(RuleId(2)),
            Action::Accept,
        ]);
        normalize_action(&mut action);
        assert_eq!(
            action,
            Action::Fork(vec![
                Action::Shift(StateId(1)),
                Action::Reduce(RuleId(2)),
                Action::Accept,
            ])
        );
    }

    #[test]
    fn normalize_action_recurses_into_nested_forks() {
        let mut action = Action::Fork(vec![
            Action::Fork(vec![Action::Reduce(RuleId(5)), Action::Shift(StateId(1))]),
            Action::Shift(StateId(0)),
        ]);
        normalize_action(&mut action);
        // Inner fork is sorted; the outer ordering pushes the inner Fork
        // (tier 5) past the bare Shift (tier 0).
        assert_eq!(
            action,
            Action::Fork(vec![
                Action::Shift(StateId(0)),
                Action::Fork(vec![Action::Shift(StateId(1)), Action::Reduce(RuleId(5))]),
            ])
        );
    }

    #[test]
    fn normalize_action_table_normalizes_every_cell() {
        let cell_a: ActionCell = vec![Action::Fork(vec![
            Action::Reduce(RuleId(4)),
            Action::Shift(StateId(2)),
            Action::Shift(StateId(2)),
        ])];
        let cell_b: ActionCell = vec![
            Action::Shift(StateId(9)),
            Action::Shift(StateId(9)),
            Action::Reduce(RuleId(1)),
        ];
        let mut table: Vec<Vec<ActionCell>> = vec![vec![cell_a, cell_b]];

        normalize_action_table(&mut table);

        // Cell A: inner Fork was sorted + deduped.
        assert_eq!(
            table[0][0],
            vec![Action::Fork(vec![
                Action::Shift(StateId(2)),
                Action::Reduce(RuleId(4)),
            ])]
        );
        // Cell B: dup removed and entries sorted by tier/id.
        assert_eq!(
            table[0][1],
            vec![Action::Shift(StateId(9)), Action::Reduce(RuleId(1))]
        );
    }
}
