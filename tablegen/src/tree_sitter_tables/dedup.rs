use super::lookup::{InternalResult, Lookup};

/// Take the states that `should_split` separates out of their groups, from the
/// group `start_group_id` on. Returns whether there were any.
#[inline]
pub(crate) fn split_state_id_groups<S>(
    states: &[S],
    state_ids_by_group_id: &mut Vec<Vec<u32>>,
    group_ids_by_state_id: &mut [u32],
    start_group_id: u32,
    mut should_split: impl FnMut(&S, &S, &[u32]) -> InternalResult<bool>,
) -> InternalResult<bool> {
    let mut result = false;

    // Use a flat bitset instead of Vec::contains for O(1) membership tests.
    let mut is_split = vec![false; states.len()];

    let mut group_id = start_group_id as usize;
    while let Some(state_ids) = state_ids_by_group_id.get(group_id) {
        let mut split_state_ids = Vec::new();

        let mut rest = state_ids.iter();
        while let Some(&left_state_id) = rest.next() {
            if *is_split.at(left_state_id, "state")? {
                continue;
            }
            let left_state = states.at(left_state_id, "state")?;

            // Identify all of the other states in the group that are incompatible with
            // this state.
            for &right_state_id in rest.clone() {
                let right_is_split = is_split.at_mut(right_state_id, "state")?;
                if *right_is_split {
                    continue;
                }
                let right_state = states.at(right_state_id, "state")?;

                if should_split(left_state, right_state, group_ids_by_state_id)? {
                    split_state_ids.push(right_state_id);
                    *right_is_split = true;
                }
            }
        }

        // If any states were removed from the group, add them all as a new group.
        if !split_state_ids.is_empty() {
            result = true;
            let new_group_id = state_ids_by_group_id.len() as u32;
            state_ids_by_group_id
                .at_mut(group_id, "group of states")?
                .retain(|id| is_split.get(*id as usize) == Some(&false));
            for id in &split_state_ids {
                *group_ids_by_state_id.at_mut(*id, "state")? = new_group_id;
                *is_split.at_mut(*id, "state")? = false;
            }

            state_ids_by_group_id.push(split_state_ids);
        }

        group_id += 1;
    }

    Ok(result)
}
