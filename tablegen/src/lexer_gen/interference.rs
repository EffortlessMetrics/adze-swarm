//! Decide whether offering one more token can change what the lexer returns.

use super::dfa::DfaPattern;
use super::{
    CandidatePattern, LEXICAL_PRECEDENCE_STEP, LONGEST_MATCH_PREFIX, ascii_shorthand_classes,
    pattern_to_candidate,
};
use adze_ir::{Grammar, SymbolId, TokenPattern};
use std::collections::{BTreeSet, HashSet};

/// Pairs of automaton states to visit for one pair of tokens, and for all of
/// them. Beyond that, the tokens are assumed to interfere.
const MAX_PAIR_STATES: usize = 1 << 14;
const MAX_TOTAL_STATES: usize = 1 << 21;

/// List every pair `(added, present)` where the lexer might return `added`
/// for input on which it would otherwise return `present`.
///
/// The answer follows the generated lexer: precedence first, then the longer
/// match, then the priority of equal matches. A pattern without an automaton
/// is assumed to interfere with every token, and so are two patterns that
/// would take too long to compare.
pub fn lexical_interference(grammar: &Grammar) -> BTreeSet<(SymbolId, SymbolId)> {
    let tokens: Vec<_> = grammar
        .tokens
        .iter()
        .map(|(&id, token)| {
            let pattern = match &token.pattern {
                TokenPattern::String(text) => {
                    format!("{LONGEST_MATCH_PREFIX}{}", regex_syntax::escape(text))
                }
                // The matcher for these spellings also starts at `_`.
                TokenPattern::Regex(_)
                    if matches!(
                        pattern_to_candidate(&token.pattern, false),
                        Some(CandidatePattern::UnicodeIdentifier)
                    ) =>
                {
                    r"[_\p{XID_Start}][_\p{XID_Continue}]*".to_owned()
                }
                TokenPattern::Regex(pattern) => pattern.clone(),
            };
            // Read the pattern as the generated lexer does.
            let automaton =
                ascii_shorthand_classes(&pattern).and_then(|pattern| DfaPattern::lower(&pattern));
            (
                id,
                automaton,
                grammar.lexical_metadata_for(id).lexical_priority,
            )
        })
        .collect();
    let mut pairs = BTreeSet::new();
    let mut budget = MAX_TOTAL_STATES;
    for (added, added_dfa, added_rank) in &tokens {
        for (present, present_dfa, present_rank) in &tokens {
            let wins = match (added_dfa, present_dfa) {
                _ if added == present => false,
                (Some(left), Some(right)) => {
                    can_win(left, *added_rank, right, *present_rank, &mut budget)
                }
                _ => true,
            };
            if wins {
                pairs.insert((*added, *present));
            }
        }
    }
    pairs
}

/// Whether some input matches both patterns and prefers `added`.
fn can_win(
    added: &DfaPattern,
    added_rank: i16,
    present: &DfaPattern,
    present_rank: i16,
    budget: &mut usize,
) -> bool {
    // Rounded as in the generated lexer, so a small tie-breaking priority
    // never reaches the next level.
    let band = |rank: i16| {
        let step = i32::from(LEXICAL_PRECEDENCE_STEP);
        (i32::from(rank) + step / 2).div_euclid(step)
    };
    let (added_band, present_band) = (band(added_rank), band(present_rank));
    if added_band < present_band {
        return false;
    }
    let wins_tie = added_rank >= present_rank;
    // Walk both automata over the same input. Record whether each pattern has
    // matched some prefix of it.
    let start = (added.start(), present.start(), false, false);
    let mut seen = HashSet::from([start]);
    let mut pending = vec![start];
    while let Some((left, right, left_matched, right_matched)) = pending.pop() {
        if *budget == 0 || seen.len() > MAX_PAIR_STATES {
            return true;
        }
        *budget -= 1;
        for byte in 0..=u8::MAX {
            let next_left = added.next(left, byte);
            let next_right = present.next(right, byte);
            let left_ends = added.matches(next_left);
            let right_ends = present.matches(next_right);
            let left_matched = left_matched || left_ends;
            if added_band > present_band {
                if left_matched && (right_matched || right_ends) {
                    return true;
                }
            } else if left_ends && if right_ends { wins_tie } else { right_matched } {
                return true;
            }
            let next = (
                next_left,
                next_right,
                left_matched,
                right_matched || right_ends,
            );
            let (left_dead, right_dead) = (
                DfaPattern::is_dead(next_left),
                DfaPattern::is_dead(next_right),
            );
            // Skip a path on which `added` can no longer win.
            let settled = left_dead && (right_dead || !next.2 || added_band == present_band);
            let reachable = !right_dead || next.3;
            if !settled && reachable && seen.insert(next) {
                pending.push(next);
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::{LexicalMetadata, Token};

    /// Whether adding the first pattern can take input from the second.
    fn wins(added: (&str, i16), present: (&str, i16)) -> bool {
        let mut grammar = Grammar::new("interference".into());
        for (id, (pattern, lexical_priority)) in [(1, added), (2, present)] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: format!("t{id}"),
                    pattern: TokenPattern::Regex(format!("{LONGEST_MATCH_PREFIX}{pattern}")),
                    fragile: false,
                },
            );
            grammar.set_lexical_metadata(
                SymbolId(id),
                LexicalMetadata {
                    immediate: false,
                    lexical_priority,
                },
            );
        }
        lexical_interference(&grammar).contains(&(SymbolId(1), SymbolId(2)))
    }

    #[test]
    fn test_only_a_longer_or_preferred_match_interferes() {
        // `-=` replaces `-`, but `-` never replaces the longer `-=`.
        assert!(wins(("-=", 1), ("-", 1)));
        assert!(!wins(("-", 1), ("-=", 1)));
        assert!(!wins((r"\(", 1), (r"\)", 1)));
        // An identifier extends a keyword and loses an equal match.
        assert!(wins(("[a-z]+", 0), ("if", 1)));
        assert!(!wins(("if", 0), ("[a-z]+", 1)));
        assert!(wins(("if", 1), ("[a-z]+", 0)));
        // A match can resume after the shorter pattern has already ended.
        assert!(wins((r"a\.\.\.b", 0), ("a", 0)));
    }

    #[test]
    fn test_precedence_decides_before_length() {
        let above = LEXICAL_PRECEDENCE_STEP;
        assert!(wins(("a", above), ("a+", 0)));
        assert!(!wins(("a+", -above), ("a", 0)));
        assert!(!wins(("b", above), ("a+", 0)));
    }

    #[test]
    fn test_the_identifier_matcher_also_starts_at_an_underscore() {
        let mut grammar = Grammar::new("identifiers".into());
        for (id, pattern) in [(1, r"\p{XID_Start}\p{XID_Continue}*"), (2, "_")] {
            grammar.tokens.insert(
                SymbolId(id),
                Token {
                    name: format!("t{id}"),
                    pattern: TokenPattern::Regex(pattern.into()),
                    fragile: false,
                },
            );
        }
        assert!(lexical_interference(&grammar).contains(&(SymbolId(1), SymbolId(2))));
    }

    #[test]
    fn test_patterns_that_take_too_long_to_compare_interfere() {
        // The cycles have coprime lengths, so the product has 200,000 states.
        assert!(wins(("(?:a{401})+b", 0), ("(?:a{503})+c", 0)));
        assert!(!wins(("(?:a{4})+b", 0), ("(?:a{5})+c", 0)));
    }

    #[test]
    fn test_a_pattern_without_an_automaton_interferes() {
        assert!(wins((r"a\b", 0), ("z", 0)));
        assert!(wins(("z", 0), (r"a\b", 0)));
    }
}
