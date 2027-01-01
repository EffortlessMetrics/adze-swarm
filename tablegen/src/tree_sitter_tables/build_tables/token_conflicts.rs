use std::cmp::Ordering;

use rustc_hash::FxHashSet;

use crate::tree_sitter_tables::{
    bitvec::BitMatrix,
    grammars::{LexicalGrammar, LexicalVariable},
    lookup::{InternalError, InternalResult, Lookup},
    nfa::{CharacterSet, NfaCursor, NfaTransition},
    rules::TokenSet,
};

/// What is known about a pair of tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct TokenConflictStatus(u8);

impl TokenConflictStatus {
    const MATCHES_PREFIX: Self = Self(1 << 0);
    const DOES_MATCH_CONTINUATION: Self = Self(1 << 1);
    const DOES_MATCH_VALID_CONT: Self = Self(1 << 2);
    const DOES_MATCH_SEPARATORS: Self = Self(1 << 3);
    const MATCHES_SAME_STRING: Self = Self(1 << 4);
    const MATCHES_DIFFERENT_STRING: Self = Self(1 << 5);

    const fn empty() -> Self {
        Self(0)
    }

    const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    const fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl std::ops::BitOr for TokenConflictStatus {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

pub(crate) struct TokenConflictMap {
    n: usize,
    status_matrix: Vec<TokenConflictStatus>,
    #[cfg(test)]
    starting_chars_by_index: Vec<CharacterSet>,
    /// Bits for fast batch conflict checks.
    /// Bit `(i, j)` is set iff [`does_conflict(i, j)`](Self::does_conflict) || [`does_match_prefix(i, j)`](Self::does_match_prefix).
    pub(crate) conflict_or_prefix: BitMatrix,
    /// Bit `(i, j)` is set iff [`does_overlap(i, j)`](Self::does_overlap) || [`does_overlap(j, i)`](Self::does_overlap).
    pub(crate) overlap_either: BitMatrix,
}

impl TokenConflictMap {
    /// Create a token conflict map based on a lexical grammar, which describes the structure
    /// of each token, and a `following_token` map, which indicates which tokens may appear
    /// immediately after each other token.
    ///
    /// This analyzes the possible kinds of overlap between each pair of tokens and stores
    /// them in a matrix.
    pub(crate) fn new(
        grammar: &LexicalGrammar,
        following_tokens: &[TokenSet],
    ) -> InternalResult<Self> {
        let mut cursor = NfaCursor::new(&grammar.nfa);
        let starting_chars = get_starting_chars(&mut cursor, grammar)?;
        let following_chars = get_following_chars(&starting_chars, following_tokens)?;

        // Pre-compute O(1) lookup: NFA state ID->owning variable index.
        // Replaces repeated O(log n) binary searches in compute_conflict_status.
        let nfa_state_to_var = (0..grammar.nfa.states.len())
            .map(|id| grammar.variable_index_for_nfa_state(id as u32))
            .collect::<Vec<usize>>();

        let n = grammar.variables.len();
        let mut result = Self {
            n,
            status_matrix: vec![TokenConflictStatus::empty(); n * n],
            #[cfg(test)]
            starting_chars_by_index: starting_chars,
            conflict_or_prefix: BitMatrix::new(n, n),
            overlap_either: BitMatrix::new(n, n),
        };
        let tokens = grammar
            .variables
            .iter()
            .zip(&following_chars)
            .enumerate()
            .map(|(index, (variable, following_chars))| ComparedToken {
                index,
                variable,
                following_chars,
            })
            .collect::<Vec<_>>();
        if tokens.len() != n {
            return Err(InternalError::Broken(
                "a token has no list of tokens after it",
            ));
        }
        for left in &tokens {
            for right in tokens.iter().take(left.index) {
                let status =
                    compute_conflict_status(&mut cursor, grammar, &nfa_state_to_var, left, right)?;
                result.set_status(left.index, right.index, status.0)?;
                result.set_status(right.index, left.index, status.1)?;
            }
        }

        // Precompute per-row bitsets for vectorized check_token_conflicts.
        let conflict_mask = TokenConflictStatus::DOES_MATCH_VALID_CONT
            | TokenConflictStatus::DOES_MATCH_SEPARATORS
            | TokenConflictStatus::MATCHES_SAME_STRING
            | TokenConflictStatus::MATCHES_PREFIX;
        let overlap_mask = TokenConflictStatus::DOES_MATCH_SEPARATORS
            | TokenConflictStatus::MATCHES_PREFIX
            | TokenConflictStatus::MATCHES_SAME_STRING
            | TokenConflictStatus::DOES_MATCH_CONTINUATION;

        for i in 0..n {
            for j in 0..n {
                let entry_ij = result.status(i, j)?;
                if entry_ij.intersects(conflict_mask) {
                    result.conflict_or_prefix.insert(i, j)?;
                }
                let entry_ji = result.status(j, i)?;
                if entry_ij.intersects(overlap_mask) || entry_ji.intersects(overlap_mask) {
                    result.overlap_either.insert(i, j)?;
                }
            }
        }
        Ok(result)
    }

    /// What is known about token `i` beside token `j`.
    #[inline]
    fn status(&self, i: usize, j: usize) -> InternalResult<TokenConflictStatus> {
        self.status_matrix
            .at(self.n * i + j, "pair of tokens")
            .copied()
    }

    fn set_status(
        &mut self,
        i: usize,
        j: usize,
        status: TokenConflictStatus,
    ) -> InternalResult<()> {
        *self
            .status_matrix
            .at_mut(self.n * i + j, "pair of tokens")? = status;
        Ok(())
    }

    /// Does token `i` match any strings that token `j` also matches, such that token `i`
    /// is preferred over token `j`?
    pub(crate) fn has_same_conflict_status(
        &self,
        a: usize,
        b: usize,
        other: usize,
    ) -> InternalResult<bool> {
        Ok(self.status(a, other)? == self.status(b, other)?)
    }

    /// Does token `i` match any strings that token `j` does *not* match?
    pub(crate) fn does_match_different_string(&self, i: usize, j: usize) -> InternalResult<bool> {
        let status = self.status(i, j)?;
        Ok(status.contains(TokenConflictStatus::MATCHES_DIFFERENT_STRING))
    }

    /// Does token `i` match any strings that token `j` also matches, where
    /// token `i` is preferred over token `j`?
    pub(crate) fn does_match_same_string(&self, i: usize, j: usize) -> InternalResult<bool> {
        let status = self.status(i, j)?;
        Ok(status.contains(TokenConflictStatus::MATCHES_SAME_STRING))
    }

    #[inline]
    pub(crate) fn does_conflict(&self, i: usize, j: usize) -> InternalResult<bool> {
        debug_assert!(i < self.n && j < self.n, "token indices out of bounds");
        Ok(self.status(i, j)?.intersects(
            TokenConflictStatus::DOES_MATCH_VALID_CONT
                | TokenConflictStatus::DOES_MATCH_SEPARATORS
                | TokenConflictStatus::MATCHES_SAME_STRING,
        ))
    }

    /// Does token `i` match any strings that are *prefixes* of strings matched by `j`?
    #[allow(dead_code)]
    pub(crate) fn does_match_prefix(&self, i: usize, j: usize) -> InternalResult<bool> {
        let status = self.status(i, j)?;
        Ok(status.contains(TokenConflictStatus::MATCHES_PREFIX))
    }

    pub(crate) fn does_match_shorter_or_longer(&self, i: usize, j: usize) -> InternalResult<bool> {
        let entry = self.status(i, j)?;
        let reverse_entry = self.status(j, i)?;
        Ok(entry.intersects(
            TokenConflictStatus::DOES_MATCH_VALID_CONT | TokenConflictStatus::DOES_MATCH_SEPARATORS,
        ) && !reverse_entry.contains(TokenConflictStatus::DOES_MATCH_SEPARATORS))
    }

    #[inline]
    pub(crate) fn does_overlap(&self, i: usize, j: usize) -> InternalResult<bool> {
        Ok(self.status(i, j)?.intersects(
            TokenConflictStatus::DOES_MATCH_SEPARATORS
                | TokenConflictStatus::MATCHES_PREFIX
                | TokenConflictStatus::MATCHES_SAME_STRING
                | TokenConflictStatus::DOES_MATCH_CONTINUATION,
        ))
    }

    pub(crate) fn prefer_token(
        grammar: &LexicalGrammar,
        left: (i32, usize),
        right: (i32, usize),
    ) -> InternalResult<bool> {
        let order = left.0.cmp(&right.0);
        if order.is_ne() {
            return Ok(order.is_gt());
        }
        let left_precedence = grammar.variable(left.1)?.implicit_precedence;
        let right_precedence = grammar.variable(right.1)?.implicit_precedence;
        Ok(match left_precedence.cmp(&right_precedence) {
            Ordering::Less => false,
            Ordering::Greater => true,
            Ordering::Equal => left.1 < right.1,
        })
    }

    #[must_use]
    pub(crate) fn prefer_transition(
        grammar: &LexicalGrammar,
        t: &NfaTransition,
        completed_id: usize,
        completed_precedence: i32,
        has_separator_transitions: bool,
    ) -> bool {
        if t.precedence < completed_precedence {
            return false;
        }
        if t.precedence == completed_precedence {
            if t.is_separator {
                return false;
            }
            if has_separator_transitions
                && !grammar
                    .variable_indices_for_nfa_states(&t.states)
                    .any(|i| i == completed_id)
            {
                return false;
            }
        }
        true
    }
}

fn get_starting_chars(
    cursor: &mut NfaCursor,
    grammar: &LexicalGrammar,
) -> InternalResult<Vec<CharacterSet>> {
    let mut result = Vec::with_capacity(grammar.variables.len());
    for variable in &grammar.variables {
        cursor.reset(vec![variable.start_state])?;
        let mut all_chars = CharacterSet::empty();
        for (chars, _) in cursor.transition_chars() {
            all_chars = all_chars.add(chars);
        }
        result.push(all_chars);
    }
    Ok(result)
}

fn get_following_chars(
    starting_chars: &[CharacterSet],
    following_tokens: &[TokenSet],
) -> InternalResult<Vec<CharacterSet>> {
    following_tokens
        .iter()
        .map(|following_tokens| {
            let mut chars = CharacterSet::empty();
            for token in following_tokens.iter() {
                if token.is_terminal() {
                    chars = chars.add(starting_chars.at(token.index, "token")?);
                }
            }
            Ok(chars)
        })
        .collect()
}

/// Hash a sorted slice of NFA state IDs to a single `u64` for use as a
/// visited-set key.
///
/// NOTE: This trades exact equality for speed. Two distinct state sets that
/// hash to the same `u64` will be treated as "already visited," potentially
/// causing the BFS to skip a state set. In practice the collision probability
/// is negligible (1 in 2^64 per comparison), but this is technically a
/// probabilistic optimization rather than an exact one.
#[inline]
fn hash_state_set(states: &[u32]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    states.hash(&mut h);
    h.finish()
}

/// One of the two tokens that `compute_conflict_status` compares.
struct ComparedToken<'a> {
    index: usize,
    variable: &'a LexicalVariable,
    following_chars: &'a CharacterSet,
}

fn compute_conflict_status(
    cursor: &mut NfaCursor,
    grammar: &LexicalGrammar,
    nfa_state_to_var: &[usize],
    left: &ComparedToken,
    right: &ComparedToken,
) -> InternalResult<(TokenConflictStatus, TokenConflictStatus)> {
    let i = left.index;
    let variable_of_state = |state_id: u32| nfa_state_to_var.at(state_id, "lexer state").copied();
    let mut visited_state_sets = FxHashSet::<u64>::default();
    let mut state_set_queue = Vec::with_capacity(4);
    state_set_queue.push(vec![left.variable.start_state, right.variable.start_state]);
    let mut result = (TokenConflictStatus::empty(), TokenConflictStatus::empty());

    while let Some(state_set) = state_set_queue.pop() {
        // If only one of the two tokens could possibly match from this state, then
        // there is no reason to analyze any of its successors. Just record the fact
        // that the token matches a string that the other token does not match.
        let Some((&first_state, other_states)) = state_set.split_first() else {
            return Err(InternalError::Broken("a lexer transition leads nowhere"));
        };
        let first_live_variable_index = variable_of_state(first_state)?;
        let mut only_one_is_live = true;
        for &state in other_states {
            if variable_of_state(state)? != first_live_variable_index {
                only_one_is_live = false;
                break;
            }
        }
        if only_one_is_live {
            if first_live_variable_index == i {
                result
                    .0
                    .insert(TokenConflictStatus::MATCHES_DIFFERENT_STRING);
            } else {
                result
                    .1
                    .insert(TokenConflictStatus::MATCHES_DIFFERENT_STRING);
            }
            continue;
        }

        // Don't pursue states where there's no potential for conflict.
        cursor.reset(state_set)?;

        // Compute lazily: most BFS states have no completions, so
        // `within_separator` is never needed in those iterations.
        let mut within_separator: Option<bool> = None;

        // Examine each possible completed token in this state.
        let mut completion = None;
        for (id, precedence) in cursor.completions() {
            let sep = *within_separator
                .get_or_insert_with(|| cursor.transition_chars().any(|(_, sep)| sep));
            if sep {
                if id == i {
                    result.0.insert(TokenConflictStatus::DOES_MATCH_SEPARATORS);
                } else {
                    result.1.insert(TokenConflictStatus::DOES_MATCH_SEPARATORS);
                }
            }

            // If the other token has already completed, then this is
            // a same-string conflict.
            if let Some((prev_id, prev_precedence)) = completion {
                if id == prev_id {
                    continue;
                }

                // Determine which of the two tokens is preferred.
                let preferred_id;
                if TokenConflictMap::prefer_token(
                    grammar,
                    (prev_precedence, prev_id),
                    (precedence, id),
                )? {
                    preferred_id = prev_id;
                } else {
                    preferred_id = id;
                    completion = Some((id, precedence));
                }

                if preferred_id == i {
                    result.0.insert(TokenConflictStatus::MATCHES_SAME_STRING);
                } else {
                    result.1.insert(TokenConflictStatus::MATCHES_SAME_STRING);
                }
            } else {
                completion = Some((id, precedence));
            }
        }

        // Examine each possible transition from this state to detect substring conflicts.
        for transition in cursor.transitions() {
            let mut can_advance = true;

            // If there is already a completed token in this state, then determine
            // if the next state can also match the completed token. If so, then
            // this is *not* a conflict.
            if let Some((completed_id, completed_precedence)) = completion {
                let mut advanced_id = None;
                let mut successor_contains_completed_id = false;
                let mut prev_var = None;
                for &state_id in &transition.states {
                    let var_id = variable_of_state(state_id)?;
                    if prev_var == Some(var_id) {
                        continue;
                    }
                    prev_var = Some(var_id);
                    if var_id == completed_id {
                        successor_contains_completed_id = true;
                        break;
                    }
                    advanced_id = Some(var_id);
                }

                // Determine which action is preferred: matching the already complete
                // token, or continuing on to try and match the other longer token.
                if let (Some(advanced_id), false) = (advanced_id, successor_contains_completed_id) {
                    if TokenConflictMap::prefer_transition(
                        grammar,
                        &transition,
                        completed_id,
                        completed_precedence,
                        within_separator.unwrap_or(false),
                    ) {
                        can_advance = true;
                        if advanced_id == i {
                            result
                                .0
                                .insert(TokenConflictStatus::DOES_MATCH_CONTINUATION);
                            if transition.characters.does_intersect(right.following_chars) {
                                result.0.insert(TokenConflictStatus::DOES_MATCH_VALID_CONT);
                            }
                        } else {
                            result
                                .1
                                .insert(TokenConflictStatus::DOES_MATCH_CONTINUATION);
                            if transition.characters.does_intersect(left.following_chars) {
                                result.1.insert(TokenConflictStatus::DOES_MATCH_VALID_CONT);
                            }
                        }
                    } else if completed_id == i {
                        result.0.insert(TokenConflictStatus::MATCHES_PREFIX);
                    } else {
                        result.1.insert(TokenConflictStatus::MATCHES_PREFIX);
                    }
                }
            }

            if can_advance && visited_state_sets.insert(hash_state_set(&transition.states)) {
                state_set_queue.push(transition.states);
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree_sitter_tables::{
        grammars::VariableType,
        prepare_grammar::{LexicalToken, expand_tokens},
        rules::{Precedence, RulePool, Symbol},
    };

    #[test]
    fn test_starting_characters() {
        let mut pool = RulePool::default();
        let empty = pool.intern("");
        let t0 = {
            let v = pool.intern("[a-f]1|0x\\d");
            pool.pattern(v, empty)
        };
        let t1 = {
            let v = pool.intern("d*ef");
            pool.pattern(v, empty)
        };
        let vars = vec![
            LexicalToken {
                name: pool.intern("token_0"),
                kind: VariableType::Named,
                root: t0,
            },
            LexicalToken {
                name: pool.intern("token_1"),
                kind: VariableType::Named,
                root: t1,
            },
        ];
        let grammar = expand_tokens(&mut pool, &vars, &[]).unwrap();

        let token_map =
            TokenConflictMap::new(&grammar, &[TokenSet::new(), TokenSet::new()]).unwrap();

        assert_eq!(
            token_map.starting_chars_by_index[0],
            CharacterSet::empty().add_range('a', 'f').add_char('0')
        );
        assert_eq!(
            token_map.starting_chars_by_index[1],
            CharacterSet::empty().add_range('d', 'e')
        );
    }

    #[test]
    fn test_token_conflicts() {
        let mut pool = RulePool::default();
        let empty = pool.intern("");
        let in_tok = {
            let s = pool.intern("in");
            pool.string(s)
        };
        let ident = {
            let v = pool.intern("\\w+");
            pool.pattern(v, empty)
        };
        let instanceof = {
            let s = pool.intern("instanceof");
            pool.string(s)
        };
        let vars = vec![
            LexicalToken {
                name: pool.intern("in"),
                kind: VariableType::Named,
                root: in_tok,
            },
            LexicalToken {
                name: pool.intern("identifier"),
                kind: VariableType::Named,
                root: ident,
            },
            LexicalToken {
                name: pool.intern("instanceof"),
                kind: VariableType::Named,
                root: instanceof,
            },
        ];
        let grammar = expand_tokens(&mut pool, &vars, &[]).unwrap();

        let var = |name| index_of_var(&pool, &grammar, name);

        let token_map = TokenConflictMap::new(
            &grammar,
            &[
                TokenSet::from_tokens([Symbol::terminal(var("identifier"))]).unwrap(),
                TokenSet::from_tokens([Symbol::terminal(var("in"))]).unwrap(),
                TokenSet::from_tokens([Symbol::terminal(var("identifier"))]).unwrap(),
            ],
        )
        .unwrap();

        // Given the string "in", the `in` token is preferrred over the `identifier` token
        assert!(
            token_map
                .does_match_same_string(var("in"), var("identifier"))
                .unwrap()
        );
        assert!(
            !token_map
                .does_match_same_string(var("identifier"), var("in"))
                .unwrap()
        );

        // Depending on what character follows, the string "in" may be treated as part of an
        // `identifier` token
        assert!(
            token_map
                .does_conflict(var("identifier"), var("in"))
                .unwrap()
        );

        // Depending on what character follows, the string "instanceof" may be treated as part
        // of an `identifier` token
        assert!(
            token_map
                .does_conflict(var("identifier"), var("instanceof"))
                .unwrap()
        );
        assert!(
            token_map
                .does_conflict(var("instanceof"), var("in"))
                .unwrap()
        );
    }

    #[test]
    fn test_token_conflicts_with_separators() {
        let mut pool = RulePool::default();
        let empty = pool.intern("");
        let sep = {
            let v = pool.intern("\\s");
            pool.pattern(v, empty)
        };
        let x = {
            let s = pool.intern("x");
            pool.string(s)
        };
        let newline = {
            let s = pool.intern("\n");
            pool.string(s)
        };
        let vars = vec![
            LexicalToken {
                name: pool.intern("x"),
                kind: VariableType::Named,
                root: x,
            },
            LexicalToken {
                name: pool.intern("newline"),
                kind: VariableType::Named,
                root: newline,
            },
        ];
        let grammar = expand_tokens(&mut pool, &vars, &[sep]).unwrap();

        let var = |name| index_of_var(&pool, &grammar, name);

        let token_map = TokenConflictMap::new(&grammar, &vec![TokenSet::new(); 4]).unwrap();

        assert!(token_map.does_conflict(var("newline"), var("x")).unwrap());
        assert!(!token_map.does_conflict(var("x"), var("newline")).unwrap());
    }

    #[test]
    fn test_token_conflicts_with_open_ended_tokens() {
        let mut pool = RulePool::default();
        let empty = pool.intern("");
        let sep = {
            let v = pool.intern("\\s");
            pool.pattern(v, empty)
        };
        let x = {
            let s = pool.intern("x");
            pool.string(s)
        };
        let anything = {
            let v = pool.intern(".*");
            let pat = pool.pattern(v, empty);
            pool.prec(Precedence::Integer(-1), pat)
        };
        let vars = vec![
            LexicalToken {
                name: pool.intern("x"),
                kind: VariableType::Named,
                root: x,
            },
            LexicalToken {
                name: pool.intern("anything"),
                kind: VariableType::Named,
                root: anything,
            },
        ];
        let grammar = expand_tokens(&mut pool, &vars, &[sep]).unwrap();

        let var = |name| index_of_var(&pool, &grammar, name);

        let token_map = TokenConflictMap::new(&grammar, &vec![TokenSet::new(); 4]).unwrap();

        assert!(
            token_map
                .does_match_shorter_or_longer(var("anything"), var("x"))
                .unwrap()
        );
        assert!(
            !token_map
                .does_match_shorter_or_longer(var("x"), var("anything"))
                .unwrap()
        );
    }

    fn index_of_var(pool: &RulePool, grammar: &LexicalGrammar, name: &str) -> usize {
        grammar
            .variables
            .iter()
            .position(|v| pool.resolve(v.name) == name)
            .unwrap()
    }
}
