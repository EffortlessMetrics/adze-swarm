//! The parser while only one reading of the text is open, which is nearly
//! always. The stack is an array then, and each action has one result.
//!
//! The steps are those of `parser.rs`. What is rare is left to it.

use crate::abi::*;
use crate::arena::Arena;
use crate::length::Length;
use crate::parser::{Pending, Stopped, TSParser};
use crate::stack::{ERROR_STATE, Entry};
use crate::subtree::{Rule, STATE_NONE, Subtree, flag};
use crate::tables::Tables;

/// Whether another action was possible for the same lookahead.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fragile {
    No,
    /// Only to make a repetition deeper on the right side, which the parser
    /// never does.
    Repetition,
    Yes,
}

/// The only thing to do for a lookahead.
pub(crate) enum Action {
    Shift {
        state: TSStateId,
        is_extra: bool,
    },
    Reduce {
        action: ReduceAction,
        fragile: Fragile,
    },
    /// Something else, or several things.
    Other,
}

#[inline]
pub(crate) fn action_of(actions: &[TSParseAction]) -> Action {
    let mut result = Action::Other;
    if let [action] = actions {
        // SAFETY: as below.
        unsafe {
            if action.kind == ACTION_REDUCE {
                return Action::Reduce {
                    action: action.reduce,
                    fragile: Fragile::No,
                };
            }
            if action.kind == ACTION_SHIFT && !action.shift.repetition {
                return Action::Shift {
                    state: action.shift.state,
                    is_extra: action.shift.extra,
                };
            }
        }
        return Action::Other;
    }
    for action in actions {
        // SAFETY: the kind tells which part of the union is there.
        let next = unsafe {
            match action.kind {
                ACTION_SHIFT if action.shift.repetition => continue,
                ACTION_SHIFT => Action::Shift {
                    state: action.shift.state,
                    is_extra: action.shift.extra,
                },
                ACTION_REDUCE => Action::Reduce {
                    action: action.reduce,
                    // All others are such repetitions, or there is no only
                    // thing to do.
                    fragile: if actions.len() > 1 {
                        Fragile::Repetition
                    } else {
                        Fragile::No
                    },
                },
                _ => return Action::Other,
            }
        };
        if !matches!(result, Action::Other) {
            return Action::Other;
        }
        result = next;
    }
    result
}

/// The node for a reduction of these entries, and where it leads to. `below` is
/// what is on the stack below them.
#[inline]
pub(crate) fn new_parent(
    language: &Tables,
    arena: &mut Arena,
    action: ReduceAction,
    children: &[Entry],
    below: (Length, TSStateId),
    fragile: Fragile,
    end_of_non_terminal_extra: bool,
) -> Entry {
    let (position, state) = below;
    let symbol = action.symbol;
    let next_state = language.goto_state(state, symbol);
    let tree = Subtree::new_node_on_stack(
        arena,
        Rule {
            symbol,
            flags: language.symbol_flags(symbol),
            production_id: action.production_id,
        },
        children,
        position,
        language.aliases(action.production_id),
        language.lang(),
    );
    // SAFETY: the node is new, and the lock is held.
    let header = unsafe { tree.header_mut() };
    let is_extra = end_of_non_terminal_extra && next_state == state;
    if is_extra {
        header.flags |= flag::EXTRA;
    }
    header.parse_state = state;
    if fragile != Fragile::No {
        header.flags |= flag::FRAGILE_LEFT | flag::FRAGILE_RIGHT;
        if fragile == Fragile::Repetition && header.flags & flag::VISIBLE == 0 {
            header.flags |= flag::LIST;
        } else {
            header.parse_state = STATE_NONE;
        }
    }
    let is_rival = children.first().is_some_and(|child| child.is_rival);
    header.flags |= u16::from(is_rival) * flag::RIVAL;
    if action.dynamic_precedence != 0 && header.child_count > 0 {
        // SAFETY: a node with children has this part.
        let parent = unsafe { &mut header.detail.parent };
        parent.dynamic_precedence += i32::from(action.dynamic_precedence);
    }
    Entry {
        tree,
        end: children.last().map_or(position, |child| child.end),
        state: next_state,
        is_extra,
        is_pending: false,
        is_rival,
    }
}

impl TSParser {
    /// Whether [`Self::run_flat`] can begin: there is only one version.
    pub(crate) fn can_run_flat(&mut self) -> bool {
        self.stack.is_single()
            && self.finished_tree.is_null()
            && !self.has_old_node_on_top()
            && self.reusable_node.tree().is_null()
            && self.lexer.logger.log.is_none()
            && self.stack.state(0) != ERROR_STATE
    }

    /// Parse as long as there is only one thing to do. Returns what is to do
    /// next.
    pub(crate) fn run_flat(&mut self, language: &Tables) -> Result<Pending, Stopped> {
        // While the stack is flat, the number only grows.
        self.stack.node_count_since_error(0);
        let arena = self.lexer.hold.get();
        if self.stack.flatten(arena) {
            let result = self.run_flat_loop::<false>(language);
            self.stack.unflatten(self.lexer.hold.get());
            return result;
        }
        // Somewhere below there are several ways down.
        self.stack.begin_segment(arena);
        let result = self.run_flat_loop::<true>(language);
        self.stack.end_segment();
        result
    }

    fn run_flat_loop<const IS_SEGMENT: bool>(
        &mut self,
        language: &Tables,
    ) -> Result<Pending, Stopped> {
        let must_count = self.options.progress_callback.is_some();
        let has_pure_scanner = self.has_pure_scanner();
        let mut did_shift = false;
        loop {
            let entries = self.stack.entries::<IS_SEGMENT>();
            let top = entries.at(entries.len() - 1);
            let (position, mut state) = (top.end, top.state);
            let last_external_token = self.stack.last_external_token(0);
            let mut lookahead = Subtree::NULL;
            let mut did_lex = true;
            if self.token_cache.token.is_null() {
                let mode = language.lex_mode(state);
                if (mode.external_lex_state == 0 || has_pure_scanner)
                    && let Some(token) = self.remembered(language, state, mode, position.bytes)
                {
                    lookahead = token;
                }
            } else {
                // The last token is only here again if it was empty.
                let mut entry = crate::parser::NO_ENTRY;
                let bytes = position.bytes;
                lookahead =
                    self.cached_token(language, state, bytes, last_external_token, &mut entry);
                did_lex = lookahead.is_null();
            }
            if lookahead.is_null() {
                lookahead = self.lex_at(language, 0, state, position);
                if !lookahead.is_null() && !self.token_cache.token.is_null() {
                    self.set_cached_token(0, Subtree::NULL, Subtree::NULL);
                }
            }
            let symbol = if lookahead.is_null() {
                SYM_END
            } else {
                lookahead.symbol()
            };
            loop {
                let entry = language.table_entry(state, symbol);
                let mut next = action_of(entry.as_slice());
                if IS_SEGMENT
                    && let Action::Reduce { action, .. } = &next
                    && !(self.stack).has_in_segment(action.child_count, self.lexer.hold.get())
                {
                    next = Action::Other;
                }
                if matches!(next, Action::Other) {
                    if did_shift {
                        self.last_position = self.last_position.max(position.bytes);
                    }
                    if did_lex && !lookahead.is_null() {
                        self.set_cached_token(position.bytes, last_external_token, lookahead);
                    }
                    return Ok(Pending {
                        lookahead,
                        needs_lex: false,
                        did_reuse: false,
                        lex_state: None,
                        entry,
                    });
                }
                if must_count && let Err(stopped) = self.check_progress(Some(position.bytes), 1) {
                    if did_shift {
                        self.last_position = self.last_position.max(position.bytes);
                    }
                    if did_lex && !lookahead.is_null() {
                        self.set_cached_token(position.bytes, last_external_token, lookahead);
                    }
                    self.stopped_at = Some(Pending {
                        lookahead,
                        needs_lex: false,
                        did_reuse: false,
                        lex_state: None,
                        entry,
                    });
                    return Err(stopped);
                }
                match next {
                    Action::Shift {
                        state: next,
                        is_extra,
                    } => {
                        if did_lex && lookahead.total_bytes() == 0 {
                            self.set_cached_token(position.bytes, last_external_token, lookahead);
                        }
                        let state = if is_extra { state } else { next };
                        self.shift_flat::<IS_SEGMENT>(state, lookahead, is_extra, position);
                        // After a stop, `last_position` is 0 up to the first token.
                        did_shift = true;
                        if IS_SEGMENT {
                            self.stack.note_segment();
                        }
                        break;
                    }
                    Action::Reduce { action, fragile } => {
                        let is_end = lookahead.is_null();
                        state = self.reduce_flat::<IS_SEGMENT>(language, action, fragile, is_end);
                        if lookahead.is_null() {
                            break;
                        }
                    }
                    Action::Other => break,
                }
            }
        }
    }

    #[inline]
    fn shift_flat<const IS_SEGMENT: bool>(
        &mut self,
        state: TSStateId,
        lookahead: Subtree,
        is_extra: bool,
        position: Length,
    ) {
        let mut tree = lookahead;
        if is_extra != tree.is_extra() {
            let arena = self.lexer.hold.get();
            // SAFETY: `make_mut` gives the only reference.
            tree = unsafe { tree.make_mut(arena).with_flag(flag::EXTRA, is_extra) };
        }
        if tree.has_external_tokens() {
            (self.stack).set_last_external_token(0, tree, self.lexer.hold.get());
        }
        let is_rival = self.is_behind(position.bytes);
        self.stack.entries::<IS_SEGMENT>().push(Entry {
            tree,
            end: position.plus(tree.total_size()),
            state,
            is_extra,
            is_pending: false,
            is_rival,
        });
    }

    #[inline]
    fn reduce_flat<const IS_SEGMENT: bool>(
        &mut self,
        language: &Tables,
        action: ReduceAction,
        fragile: Fragile,
        end_of_non_terminal_extra: bool,
    ) -> TSStateId {
        let arena = self.lexer.hold.get();
        let flat = self.stack.entries::<IS_SEGMENT>();
        let length = flat.len();
        // Extras do not count as children, and those on top stay there.
        let mut start = length;
        let mut left = action.child_count;
        for entry in flat.iter().rev() {
            if left == 0 {
                break;
            }
            left -= u8::from(!entry.is_extra);
            start -= 1;
        }
        if !IS_SEGMENT {
            self.stack.lowest = self.stack.lowest.min(start);
        }
        let flat = self.stack.entries::<IS_SEGMENT>();
        let (others, children) = flat.split_at_checked(start).unwrap_or_default();
        let extras = children.iter().rev().take_while(|entry| entry.is_extra);
        let count = children.len() - extras.count();
        let (below, state) = (others.last()).map_or((Length::ZERO, 1), |top| (top.end, top.state));
        let parent = new_parent(
            language,
            arena,
            action,
            children.get(..count).unwrap_or_default(),
            (below, state),
            fragile,
            end_of_non_terminal_extra,
        );
        let next_state = parent.state;
        if count > 0 && start + count == length {
            flat.truncate(start + 1);
            if let Some(top) = flat.last_mut() {
                *top = parent;
            }
        } else {
            flat.splice(start..start + count, [parent]);
            for entry in flat.iter_mut().skip(start + 1) {
                entry.state = next_state;
            }
        }
        next_state
    }
}
