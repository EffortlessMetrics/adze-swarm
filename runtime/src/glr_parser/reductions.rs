//! GLR reduction closure for a single real or synthetic lookahead.

use super::{GLRParser, ParseStack, actions};
use crate::subtree::{Subtree, SubtreeNode};
use adze_glr_core::Action;
use adze_ir::{RuleId, StateId, Symbol, SymbolId};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// A zero-width step is local to one derivation. Two different prefixes
/// can legitimately enter the same nullable suffix on the same lookahead.
#[derive(Clone, Default)]
struct EmptySteps(HashMap<(StateId, RuleId), usize>);

impl EmptySteps {
    fn admit(&mut self, stack: &ParseStack, rule: RuleId) -> bool {
        let depth = stack.nodes.len();
        let previous = self
            .0
            .entry((stack.current_state(), rule))
            .or_insert(usize::MAX);
        if depth >= *previous {
            return false;
        }
        *previous = depth;
        true
    }
}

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
                worklist.push_back((stack, EmptySteps::default()));
            }
        }

        // Get the column index for the lookahead token
        let symbol_idx = self.table.symbol_to_index.get(&token).copied();

        // The work limit bounds conflict expansion. Deterministic steps
        // do not spend this budget or copy the prefix of a deep stack.
        let mut conflicts = 0;
        const MAX_CONFLICTS: usize = 64;
        'branch: while let Some((mut stack, mut empty_steps)) = worklist.pop_front() {
            let mut unary_steps = 0;
            let action_cell = loop {
                let cell = symbol_idx
                    .map(|idx| actions::choices(self.action_cell(stack.current_state(), idx)))
                    .unwrap_or_default();
                let [Action::Reduce(rule)] = cell.as_slice() else {
                    break cell;
                };
                match self.rule_rhs_len(*rule) {
                    None => continue 'branch,
                    Some(0) if !empty_steps.admit(&stack, *rule) => continue 'branch,
                    Some(1) => {
                        // A unary reduction leaves the stack below its top
                        // unchanged. Revisiting a state in this chain would
                        // repeat the same deterministic step forever.
                        unary_steps += 1;
                        if unary_steps > self.table.action_table.len() {
                            continue 'branch;
                        }
                    }
                    // Empty steps have their own cycle check. Other widths
                    // strictly decrease stack depth.
                    _ => unary_steps = 0,
                }
                if self
                    .perform_reduction_on_stack(&mut stack, *rule, lookahead_start)
                    .is_none()
                {
                    continue 'branch;
                }
            };

            debug_glr!(
                "DEBUG reduce_closure: Processing state {} for token {} ({} actions)",
                stack.current_state().0,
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

            if conflicts >= MAX_CONFLICTS {
                // Preserve already reachable shifts and accepts even if
                // another branch exhausted the conflict budget.
                continue;
            }
            conflicts += 1;
            for (rule_id, _) in reduces {
                let Some(rhs_len) = self.rule_rhs_len(rule_id) else {
                    continue;
                };
                let mut history = empty_steps.clone();
                if rhs_len == 0 && !history.admit(&stack, rule_id) {
                    continue;
                }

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

                // A reduction constructs a fresh top. Allocation addresses
                // from discarded branches may already have been reused.
                worklist.push_back((reduced_stack, history));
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

        // Only the accepted reduction knows which projection belongs to
        // this parent. Preserve its slots even when the RHS is a placeholder.
        let children_with_fields = children
            .into_iter()
            .enumerate()
            .map(|(idx, child)| {
                let field_id = rule
                    .fields
                    .iter()
                    .find(|(_, pos)| *pos == idx)
                    .map(|(field_id, _)| field_id.0)
                    .unwrap_or(crate::subtree::FIELD_NONE);
                let edge = crate::subtree::ChildEdge::new(child, field_id);
                #[cfg(all(feature = "glr", feature = "pure-rust"))]
                let edge = {
                    use crate::subtree::EdgeAlias;
                    let alias = self
                        .table
                        .alias_sequences
                        .get(usize::from(rule_id.0))
                        .and_then(|row| row.get(idx))
                        .copied()
                        .flatten()
                        .filter(|_| !edge.subtree.node.is_error)
                        .map(EdgeAlias::Column)
                        .unwrap_or(EdgeAlias::Resolved(None));
                    crate::subtree::ChildEdge { alias, ..edge }
                };
                edge
            })
            .collect();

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
