//! GLR reduction closure for a single real or synthetic lookahead.

use super::{GLRParser, ParseStack, actions};
use crate::subtree::{Subtree, SubtreeNode};
use adze_glr_core::Action;
use adze_ir::{RuleId, StateId, Symbol, SymbolId};
use std::sync::Arc;

impl GLRParser {
    /// RHS length for `rule_id`; `None` for rules a malformed table omits.
    fn rule_rhs_len(&self, rule_id: RuleId) -> Option<usize> {
        self.table
            .rules
            .get(rule_id.0 as usize)
            .map(|rule| rule.rhs_len as usize)
    }

    /// Follow reductions for this token before shifting it. A conflict
    /// preserves the original stack for the shift and explores each
    /// reduction on a separate stack. Never shift from the worklist.
    pub(super) fn reduce_until_saturated(
        &mut self,
        stacks: Vec<ParseStack>,
        token: SymbolId,
        lookahead_start: usize,
    ) -> Vec<ParseStack> {
        use std::collections::{HashSet, VecDeque};

        // Track which reductions we've already applied at a given position
        // to avoid infinite epsilon loops
        #[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
        struct RedStamp {
            state: StateId,
            rule: RuleId,
            start: usize, // start byte position for precise stamping
            end: usize,   // end byte position to prevent epsilon re-fires at same position
        }
        let mut seen_reductions = HashSet::<RedStamp>::new();

        // Discard duplicate tops by identity without ordering by allocation address.
        let mut seen_tops = HashSet::<(u16, usize)>::new(); // (state, top_ptr)

        // Worklist of stacks to try reduces from
        let mut worklist = VecDeque::new();

        // Result stacks that are fully saturated (no more reductions possible)
        let mut saturated_stacks = Vec::new();

        // Stacks that have shift actions (need to be preserved for phase 2)
        let mut shift_stacks = Vec::new();

        // Initialize worklist with input stacks
        for stack in stacks {
            let state = stack.current_state();
            // For empty stacks, use stack ID as discriminator to avoid collapsing all empty stacks
            let top_ptr = stack
                .nodes
                .last()
                .map(|n| Arc::as_ptr(n) as usize)
                .unwrap_or(stack.id);
            if seen_tops.insert((state.0, top_ptr)) {
                worklist.push_back(stack);
            }
        }

        // Get the column index for the lookahead token
        let symbol_idx = self.table.symbol_to_index.get(&token).copied();

        // Bound cycles and branching, while allowing deterministic
        // reductions that strictly decrease the number of stack entries.
        let mut steps = 0usize;
        const MAX_STEPS: usize = 64;
        while let Some(mut stack) = worklist.pop_front() {
            let state = stack.current_state();

            // Empty productions consume no input, but they still require
            // permission from this lookahead, including at EOF.
            let action_cell = symbol_idx
                .map(|idx| actions::choices(self.action_cell(state, idx)))
                .unwrap_or_default();

            if let [Action::Reduce(rule)] = action_cell.as_slice()
                && self.rule_rhs_len(*rule).is_some_and(|width| width > 1)
            {
                // Pop at least two entries and push one. This path cannot
                // loop or fork, and needs no copy of the stack prefix.
                if self
                    .perform_reduction_on_stack(&mut stack, *rule, lookahead_start)
                    .is_some()
                {
                    worklist.push_back(stack);
                }
                continue;
            }
            if steps >= MAX_STEPS {
                debug_glr!("Reached max closure steps ({})", MAX_STEPS);
                break;
            }
            steps += 1;

            debug_glr!(
                "DEBUG reduce_closure: Processing state {} for token {} ({} actions)",
                state.0,
                token.0,
                action_cell.len()
            );

            // Extract reduce actions from the specific column
            let mut reduces: smallvec::SmallVec<[(RuleId, i32); 2]> = action_cell
                .iter()
                .filter_map(|a| match a {
                    Action::Reduce(rid) => Some((*rid, self.action_priority(a))),
                    _ => None,
                })
                .collect();

            // Sort by priority (highest first)
            reduces.sort_by_key(|(_, prio)| -prio);

            let has_shift = action_cell.iter().any(|a| matches!(a, Action::Shift(_)));
            let has_accept = action_cell.iter().any(|a| matches!(a, Action::Accept));
            if reduces.is_empty() {
                if has_shift && !has_accept {
                    shift_stacks.push(stack);
                } else {
                    saturated_stacks.push(stack);
                }
                continue;
            }

            // Preserve one copy for the consuming phase of a conflict.
            if has_accept {
                saturated_stacks.push(stack.clone());
            } else if has_shift {
                shift_stacks.push(stack.clone());
            }

            // Apply each reduce action
            let mut any_reduction_applied = false;
            for (rule_id, _) in reduces {
                // Guard against repeated application at same position (epsilon loop prevention)
                // Use the parse table to check if this is an epsilon reduction.
                // A reduce naming a rule the table does not contain cannot be
                // applied; skip it instead of panicking on the lookup.
                let Some(rhs_len) = self.rule_rhs_len(rule_id) else {
                    continue;
                };

                // Only stamp epsilon reductions to prevent loops
                if rhs_len == 0 {
                    let (start_byte, end_byte) = if let Some(n) = stack.nodes.last() {
                        (n.node.byte_range.start, n.node.byte_range.end)
                    } else {
                        (lookahead_start, lookahead_start)
                    };
                    let stamp = RedStamp {
                        state: stack.current_state(),
                        rule: rule_id,
                        start: start_byte,
                        end: end_byte,
                    };

                    if !seen_reductions.insert(stamp) {
                        debug_glr!(
                            "  Skipping epsilon re-fire: state {} rule {} at {}..{}",
                            stamp.state.0,
                            rule_id.0,
                            stamp.start,
                            stamp.end
                        );
                        continue;
                    }
                }
                // No stamping for non-epsilon reductions

                debug_glr!("  Applying reduction: rule {}", rule_id.0);

                // Fork the stack for this reduction
                let mut reduced_stack = stack.fork(self.next_stack_id);
                self.next_stack_id += 1;
                self.record_runtime_fork();

                // Apply the reduction (this will pop symbols and push via GOTO)
                if self
                    .perform_reduction_on_stack(&mut reduced_stack, rule_id, lookahead_start)
                    .is_none()
                {
                    continue;
                }

                // The new top state after GOTO might have more reduces for the same lookahead
                let new_state = reduced_stack.current_state();

                // Use pointer-based key to match closure-local dedup
                // For empty stacks, use stack ID to avoid collapsing them
                let top_ptr = reduced_stack
                    .nodes
                    .last()
                    .map(|n| Arc::as_ptr(n) as usize)
                    .unwrap_or(reduced_stack.id);
                let key = (new_state.0, top_ptr);

                if seen_tops.insert(key) {
                    // This is a new top we haven't explored - add to worklist for cascading
                    debug_glr!(
                        "  New top reached: state {} - adding to worklist",
                        new_state.0
                    );
                    worklist.push_back(reduced_stack);
                    any_reduction_applied = true;
                } else {
                    // We've already processed this top - it's saturated
                    debug_glr!("  Top already seen: state {} - saturated", new_state.0);
                    saturated_stacks.push(reduced_stack);
                }
            }

            // If no reductions were applied from this stack and it has no shift/accept,
            // then this stack is fully saturated
            if !any_reduction_applied && !has_shift && !has_accept {
                saturated_stacks.push(stack);
            }
        }

        // Combine saturated stacks and shift stacks
        let mut result = saturated_stacks;
        result.extend(shift_stacks);

        // Closure-local deduplication: drop exact duplicates by (state,
        // top-node identity). This prevents epsilon chains from blowing up.
        // The first stack of each duplicate group survives, in construction
        // order. This intentionally does not sort by the top-node pointer:
        // heap addresses differ per process, and grouping by a stable
        // first-wins retain gives the same survivor set deterministically.
        // Stacks with no nodes are keyed by state alone; they may be valid
        // initial states, so only exact state duplicates are dropped.
        seen_tops.clear();
        result.retain(|stack| {
            let top_key = stack
                .nodes
                .last()
                .map(|node| Arc::as_ptr(node) as usize)
                .unwrap_or(0);
            seen_tops.insert((stack.current_state().0, top_key))
        });

        debug_glr!("DEBUG reduce_closure: Returning {} stacks", result.len());

        result
    }

    /// Validate the pop count and destination before consuming children. A missing
    /// GOTO must never leave the popped prefix on the worklist.
    fn perform_reduction_on_stack(
        &self,
        stack: &mut ParseStack,
        rule_id: RuleId,
        lookahead_start: usize,
    ) -> Option<()> {
        // Rule IDs index the grammar in table order. Multiple rules may
        // legitimately share the same production metadata slot.
        let rule = self.grammar.rule_by_id(rule_id)?;
        let entry = self.table.rules.get(usize::from(rule_id.0))?;
        // The generated ABI stores the pop count, but may supply only
        // placeholder symbols or aliases for the RHS. The LR action selects
        // the production. Comparing child symbols here rejects valid tables.
        let width = match rule.rhs.as_slice() {
            [Symbol::Epsilon] => 0,
            rhs => rhs.len(),
        };
        if entry.lhs != rule.lhs || usize::from(entry.rhs_len) != width || stack.nodes.len() < width
        {
            return None;
        }
        let base = *stack.states.iter().rev().nth(width)?;
        let next = self.goto_next_state(base, rule.lhs)?;
        let children = stack.pop(width);

        let byte_range = if let (Some(first), Some(last)) = (children.first(), children.last()) {
            // Normal: span from first child start to last child end
            first.node.byte_range.start..last.node.byte_range.end
        } else {
            // Epsilon: zero-width span at the current lookahead start
            lookahead_start..lookahead_start
        };

        let node = SubtreeNode {
            symbol_id: rule.lhs,
            is_error: false,
            byte_range,
        };

        // Apply field mappings to children
        let children_with_fields = if rule.fields.is_empty() {
            // No fields, use FIELD_NONE for all children
            children
                .into_iter()
                .map(crate::subtree::ChildEdge::new_without_field)
                .collect()
        } else {
            // Apply field mappings based on rule.fields
            let mut result = Vec::with_capacity(children.len());
            for (idx, child) in children.into_iter().enumerate() {
                // Find field ID for this child position
                let field_id = rule
                    .fields
                    .iter()
                    .find(|(_, pos)| *pos == idx)
                    .map(|(field_id, _)| field_id.0)
                    .unwrap_or(crate::subtree::FIELD_NONE);

                result.push(crate::subtree::ChildEdge::new(child, field_id));
            }
            result
        };

        // Check if this rule has precedence (static or dynamic)
        let dynamic_prec = match &rule.precedence {
            Some(adze_ir::PrecedenceKind::Dynamic(prec)) => *prec as i32,
            Some(adze_ir::PrecedenceKind::Static(prec)) => *prec as i32, // Add support for static precedence
            None => 0,
        };

        let subtree = Arc::new(Subtree::with_dynamic_prec_and_fields(
            node,
            children_with_fields,
            dynamic_prec,
        ));

        stack.push(next, subtree);
        Some(())
    }
}
