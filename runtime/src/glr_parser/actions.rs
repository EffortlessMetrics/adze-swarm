//! Normalize plain and nested conflict cells for both phases of the GLR loop.

use adze_glr_core::Action;
use smallvec::SmallVec;

/// Visit alternatives in table order. The usual shift, reduce and two-way
/// conflict fit inline. Keep nested forks off the call stack.
pub(super) fn choices(cell: &[Action]) -> SmallVec<[Action; 2]> {
    let mut result = SmallVec::new();
    let mut pending = SmallVec::<[_; 2]>::new();
    pending.push(cell.iter());
    while let Some(iter) = pending.last_mut() {
        match iter.next() {
            Some(Action::Fork(children)) => pending.push(children.iter()),
            Some(action) => result.push(action.clone()),
            None => {
                pending.pop();
            }
        }
    }
    result
}
