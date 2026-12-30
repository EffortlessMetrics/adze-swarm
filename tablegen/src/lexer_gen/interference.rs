//! Decide whether offering one more token can change what the lexer returns.

use super::dfa::DfaPattern;
use super::keywords::Keywords;
use super::{
    CandidatePattern, LEXICAL_PRECEDENCE_STEP, LONGEST_MATCH_PREFIX, ascii_shorthand_classes,
    fixed_text_len, pattern_to_candidate, word_terminal,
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
///
/// The declared word token also protects keywords in a mode that does not
/// offer it: `if` is not found at the start of `iffy`. Offering the word ends
/// that check. A keyword that outranks the word would then match, so such a
/// pair is listed too.
pub fn lexical_interference(grammar: &Grammar) -> BTreeSet<(SymbolId, SymbolId)> {
    let keywords = Keywords::new(grammar)
        .map(|keywords| keywords.possible())
        .unwrap_or_default();
    let tokens: Vec<_> = grammar
        .tokens
        .iter()
        .map(|(&id, token)| {
            let automaton = token_automaton(&token.pattern);
            let text = match &token.pattern {
                TokenPattern::String(_) => true,
                TokenPattern::Regex(text) => {
                    fixed_text_len(text).is_some() || keywords.contains(&id)
                }
            };
            (
                id,
                automaton,
                grammar.lexical_metadata_for(id).lexical_priority,
                text,
            )
        })
        .collect();
    let word = word_terminal(grammar);
    let mut pairs = BTreeSet::new();
    let mut budget = MAX_TOTAL_STATES;
    for (added, added_dfa, added_rank, _) in &tokens {
        for (present, present_dfa, present_rank, present_is_text) in &tokens {
            let wins = match (added_dfa, present_dfa) {
                _ if added == present => false,
                (Some(left), Some(right)) => {
                    let ends_check = word == Some(*added)
                        && *present_is_text
                        && band(*present_rank) > band(*added_rank);
                    // With these two ranks only a longer word counts.
                    let (added_rank, present_rank) = if ends_check {
                        (0, 1)
                    } else {
                        (*added_rank, *present_rank)
                    };
                    can_win(left, added_rank, right, present_rank, &mut budget)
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

/// The automaton of a token as the generated lexer matches it.
pub(super) fn token_automaton(pattern: &TokenPattern) -> Option<DfaPattern> {
    let text = match pattern {
        TokenPattern::String(text) => {
            format!("{LONGEST_MATCH_PREFIX}{}", regex_syntax::escape(text))
        }
        // The matcher for these spellings also starts at `_`, and it accepts
        // every alphanumeric character.
        TokenPattern::Regex(_)
            if matches!(
                pattern_to_candidate(pattern, false),
                Some(CandidatePattern::UnicodeIdentifier)
            ) =>
        {
            r"[_\p{XID_Start}\p{Alphabetic}][_\p{XID_Continue}\p{Alphabetic}\p{N}\x{1AB0}-\x{1AFF}\x{1DC0}-\x{1DFF}\x{20D0}-\x{20FF}\x{FE20}-\x{FE2F}]*".to_owned()
        }
        TokenPattern::Regex(pattern) => pattern.clone(),
    };
    ascii_shorthand_classes(&text).and_then(|text| DfaPattern::lower(&text))
}

/// The precedence level of a priority. Rounded as in the generated lexer, so a
/// small tie-breaking priority never reaches the next level.
pub(super) fn band(rank: i16) -> i32 {
    let step = i32::from(LEXICAL_PRECEDENCE_STEP);
    (i32::from(rank) + step / 2).div_euclid(step)
}

/// Whether some input matches both patterns and prefers `added`.
fn can_win(
    added: &DfaPattern,
    added_rank: i16,
    present: &DfaPattern,
    present_rank: i16,
    budget: &mut usize,
) -> bool {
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

    fn token(grammar: &mut Grammar, id: u16, pattern: TokenPattern, lexical_priority: i16) {
        let token = Token {
            name: format!("t{id}"),
            pattern,
            fragile: false,
        };
        grammar.tokens.insert(SymbolId(id), token);
        let metadata = LexicalMetadata {
            immediate: false,
            lexical_priority,
        };
        grammar.set_lexical_metadata(SymbolId(id), metadata);
    }

    #[test]
    fn test_identifier_facts_follow_the_generated_matcher() {
        let mut grammar = Grammar::new("identifier".into());
        let identifier = TokenPattern::Regex(r"\p{XID_Start}\p{XID_Continue}*".into());
        token(&mut grammar, 1, identifier, 1);
        for (id, text) in [(2, "a\u{b2}"), (3, "a\u{20d0}"), (4, "\u{b2}")] {
            token(&mut grammar, id, TokenPattern::String(text.into()), 0);
        }
        // `char::is_alphanumeric` accepts a superscript, but not as a start.
        let beaten: Vec<_> = lexical_interference(&grammar)
            .into_iter()
            .filter(|(added, _)| *added == SymbolId(1))
            .map(|(_, present)| present.0)
            .collect();
        assert_eq!(beaten, [2, 3]);
    }

    #[test]
    fn test_offering_the_word_ends_the_keyword_check() {
        let mut grammar = Grammar::new("word".into());
        token(&mut grammar, 1, TokenPattern::Regex("[a-z]+".into()), 0);
        token(&mut grammar, 2, TokenPattern::String("if".into()), 256);
        token(&mut grammar, 3, TokenPattern::String("+".into()), 256);
        let keyword = (SymbolId(1), SymbolId(2));
        assert!(!lexical_interference(&grammar).contains(&keyword));
        grammar.word_token = Some(SymbolId(1));
        let pairs = lexical_interference(&grammar);
        assert!(pairs.contains(&keyword));
        assert!(!pairs.contains(&(SymbolId(1), SymbolId(3))));
    }
}
