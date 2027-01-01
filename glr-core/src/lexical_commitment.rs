//! Lexical commitment contract for stack-aware GLR streaming lexing (#928).
//!
//! Policy: **one token for all stacks, unless a stack reads a shorter
//! operator**. In `List<List<T>> x`, a stack inside type arguments reads `>`,
//! while an expression stack reads `>>`. Both can be right about the text.
//!
//! At each position the driver selects one candidate per active mode, then the
//! best of those with [`select_global_lexical_candidate`]. All stacks take that
//! token. Those that cannot shift it end. Only stacks whose own token is a
//! shorter operator at the same place wait and lex again there. Stacks behind
//! the others always go next, and stacks that reach one position in one state
//! join again.
//!
//! Every other difference between modes is a stack that knows less. It would
//! read the keyword that another stack expects as a name, or skip the line end
//! that another stack reads.
//!
//! A grammar written for Tree-sitter expects what its parser does: every stack
//! takes its own token. [`crate::Driver::read_tokens_per_stack`] selects that.
//!
//! If no stack can use any token, recovery starts from all of them with the
//! first token.

use crate::driver::GlrError;
use crate::tables::Tables;
use crate::ts_lexer::NextToken;
use crate::{ParseTable, StateId, SymbolId};

/// Identifier of the former policy, one token for all stacks.
#[deprecated(
    since = "0.10.0",
    note = "a stack can now read a shorter operator than the others"
)]
pub const GLOBAL_LEXICAL_COMMITMENT_POLICY: &str = "global";

/// Whether a token with this text can be split into shorter ones. Quotes begin
/// text that another token would not continue, and `_` belongs to words.
pub(crate) fn is_operator(text: &str) -> bool {
    text.bytes()
        .all(|byte| byte.is_ascii_punctuation() && !matches!(byte, b'"' | b'\'' | b'`' | b'_'))
}

/// Maximum token candidates considered at one position before failing closed.
pub const MAX_LEX_CANDIDATES_PER_POSITION: usize = 64;

/// Whether a candidate token originated from the internal or external lexer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateOrigin {
    /// Generated/internal lexer (`lex_fn`).
    Internal,
    /// External scanner callback.
    External,
}

/// One lexical candidate at the current position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenCandidate {
    /// Token kind and byte range proposed at the current input position.
    pub token: NextToken,
    /// Lexer or scanner that supplied the token.
    pub origin: CandidateOrigin,
}

/// Deterministic reason the candidate was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LexicalSelectionReason {
    /// The initial candidate stayed in the lead, even if others were considered.
    SoleCandidate,
    /// The winner starts before the previous leader, which had stepped over
    /// text that a stack can use as a token, such as a newline.
    EarlierStart,
    /// The winner consumed more input bytes than the previous leader.
    LongerMatch,
    /// The winner had an action on an active stack and displaced an
    /// equal-length candidate with no action on any active stack.
    ActionableOverNonActionable,
    /// An internal token won a tie in length and action availability.
    PreferredInternalOrigin,
    /// The smaller symbol ID broke a tie in length, action availability and origin.
    LowerSymbolId,
}

/// Result of the selection at one position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexicalSelection {
    /// Token that the driver tries first.
    pub token: NextToken,
    /// How this candidate took the lead during selection.
    pub reason: LexicalSelectionReason,
}

/// Indices of active stacks whose top state accepts an action on `kind`.
#[must_use]
pub fn compatible_stack_indices(
    tables: &ParseTable,
    stack_tops: &[StateId],
    kind: u32,
) -> Vec<usize> {
    let Ok(id) = u16::try_from(kind) else {
        return Vec::new();
    };
    let sym = SymbolId(id);
    stack_tops
        .iter()
        .enumerate()
        .filter_map(|(idx, top)| {
            if tables.actions(*top, sym).is_empty() {
                None
            } else {
                Some(idx)
            }
        })
        .collect()
}

/// Whether any active stack can act on `kind`.
#[must_use]
pub fn has_action_for_any_stack(tables: &ParseTable, stack_tops: &[StateId], kind: u32) -> bool {
    can_act(tables.into(), stack_tops, kind)
}

fn can_act(tables: Tables<'_>, stack_tops: &[StateId], kind: u32) -> bool {
    u16::try_from(kind).is_ok_and(|symbol| {
        let mut tops = stack_tops.iter();
        tops.any(|top| !tables.actions(*top, SymbolId(symbol)).is_empty())
    })
}

/// Select the best candidate for these stack tops: the earliest, then the
/// longest, then one that a stack can act on, then an internal one, then the
/// lowest symbol ID.
pub fn select_global_lexical_candidate(
    tables: &ParseTable,
    candidates: &[TokenCandidate],
    stack_tops: &[StateId],
) -> Result<LexicalSelection, GlrError> {
    select_candidate(tables.into(), candidates, stack_tops)
}

pub(crate) fn select_candidate(
    tables: Tables<'_>,
    candidates: &[TokenCandidate],
    stack_tops: &[StateId],
) -> Result<LexicalSelection, GlrError> {
    if candidates.is_empty() {
        return Err(GlrError::Parse(
            "no valid token candidate at lexical commitment point".to_string(),
        ));
    }
    if candidates.len() > MAX_LEX_CANDIDATES_PER_POSITION {
        return Err(GlrError::Parse(format!(
            "lexical candidate limit ({}) exceeded at commitment point",
            MAX_LEX_CANDIDATES_PER_POSITION
        )));
    }

    let mut best: Option<(TokenCandidate, LexicalSelectionReason)> = None;

    for candidate in candidates {
        let token = candidate.token;
        if token.start > token.end || u16::try_from(token.kind).is_err() {
            return Err(GlrError::Lex(format!(
                "invalid token candidate {} at {}..{}",
                token.kind, token.start, token.end
            )));
        }

        let Some((best_candidate, _best_reason)) = best else {
            best = Some((*candidate, LexicalSelectionReason::SoleCandidate));
            continue;
        };

        // A candidate that starts later treats the text before it as an extra.
        // Where another stack reads that text as a token, dropping it would
        // lose the only parse that accounts for it.
        if token.start != best_candidate.token.start {
            if token.start < best_candidate.token.start {
                best = Some((*candidate, LexicalSelectionReason::EarlierStart));
            }
            continue;
        }

        let best_len = (best_candidate.token.end - best_candidate.token.start) as i64;
        let cand_len = (token.end - token.start) as i64;

        if cand_len > best_len {
            best = Some((*candidate, LexicalSelectionReason::LongerMatch));
            continue;
        }
        if cand_len < best_len {
            continue;
        }

        let cand_actionable = can_act(tables, stack_tops, token.kind);
        let best_actionable = can_act(tables, stack_tops, best_candidate.token.kind);

        if cand_actionable && !best_actionable {
            best = Some((
                *candidate,
                LexicalSelectionReason::ActionableOverNonActionable,
            ));
            continue;
        }
        if !cand_actionable && best_actionable {
            continue;
        }

        if candidate.origin == CandidateOrigin::Internal
            && best_candidate.origin == CandidateOrigin::External
        {
            best = Some((*candidate, LexicalSelectionReason::PreferredInternalOrigin));
            continue;
        }
        if candidate.origin == CandidateOrigin::External
            && best_candidate.origin == CandidateOrigin::Internal
        {
            continue;
        }

        if token.kind < best_candidate.token.kind {
            best = Some((*candidate, LexicalSelectionReason::LowerSymbolId));
        }
    }

    best.map(|(candidate, reason)| LexicalSelection {
        token: candidate.token,
        reason,
    })
    .ok_or_else(|| {
        GlrError::Parse("no valid token candidate after lexical commitment filtering".to_string())
    })
}
