//! Decide whether offering one more token can change what the lexer returns.

use super::dfa::DfaPattern;
use super::keywords::{Keywords, imported_word, ranks};
use super::{
    CandidatePattern, LEXICAL_PRECEDENCE_STEP, LONGEST_MATCH_PREFIX, ascii_shorthand_classes,
    fixed_text_len, matched_pattern, pattern_to_candidate, word_terminal,
};
use adze_ir::{Grammar, SEPARATOR_PRIORITY, SymbolId, TokenPattern};
use rustc_hash::FxHashSet;
use std::cmp::Reverse;
use std::collections::BTreeSet;

/// Pairs of automaton states to visit for one pair of tokens, and for all of
/// them. Beyond that, the tokens are assumed to interfere.
pub(super) const MAX_PAIR_STATES: usize = 1 << 14;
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
///
/// In an imported grammar, keywords have the priority of the word. Whether a
/// token is a keyword also depends on the parser states, which are not known
/// yet. A pair is therefore listed if it interferes with either priority.
pub fn lexical_interference(grammar: &Grammar) -> BTreeSet<(SymbolId, SymbolId)> {
    let tokens = automata(grammar);
    let word = word_terminal(grammar);
    let mut pairs = BTreeSet::new();
    let mut budget = MAX_TOTAL_STATES;
    let spaced = spaced(&tokens);
    let ranked = imported_word(grammar)
        .map(|word| ranks(grammar, word, &keywords(grammar, word)))
        .unwrap_or_default();
    let rank = |id: &SymbolId, declared: i16| ranked.get(id).copied().unwrap_or(declared);
    for (added, added_dfa, added_rank, _) in &tokens {
        for (present, present_dfa, present_rank, present_is_text) in &tokens {
            let mut wins = |added_rank: &i16, present_rank: &i16| match (added_dfa, present_dfa) {
                _ if added == present => false,
                _ if spaced.contains(present) && band(*added_rank) > band(*present_rank) => true,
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
            let as_word = (rank(added, *added_rank), rank(present, *present_rank));
            let order =
                |added: i16, present: i16| (band(added), band(present), added.cmp(&present));
            let moved = order(as_word.0, as_word.1) != order(*added_rank, *present_rank);
            if wins(added_rank, present_rank) || (moved && wins(&as_word.0, &as_word.1)) {
                pairs.insert((*added, *present));
            }
        }
    }
    pairs
}

pub(super) fn automaton_of(grammar: &Grammar, id: SymbolId) -> Option<DfaPattern> {
    let token = grammar.tokens.get(&id)?;
    token_automaton(&matched_pattern(grammar, id, token))
}

/// Whether `token` can begin with a byte that `other` cannot begin with.
/// Assumed if a pattern has no automaton.
pub fn begins_apart(grammar: &Grammar, token: SymbolId, other: SymbolId) -> bool {
    let (Some(token), Some(other)) = (automaton_of(grammar, token), automaton_of(grammar, other))
    else {
        return true;
    };
    let begins = |dfa: &DfaPattern, byte| !DfaPattern::is_dead(dfa.next(dfa.start(), byte));
    (0..=u8::MAX).any(|byte| begins(&token, byte) && !begins(&other, byte))
}

/// Whether some text is a whole match of both tokens. Assumed if a pattern has
/// no automaton.
pub fn share_a_match(grammar: &Grammar, left: SymbolId, right: SymbolId) -> bool {
    let (Some(left), Some(right)) = (automaton_of(grammar, left), automaton_of(grammar, right))
    else {
        return true;
    };
    pair_states(&left, &right).is_none_or(|mut states| states.any(|(left, right)| left && right))
}

/// Every token with its automaton, its lexical priority and whether it is one
/// fixed text.
fn automata(grammar: &Grammar) -> Vec<Automaton> {
    let keywords = Keywords::new(grammar)
        .map(|keywords| keywords.possible())
        .unwrap_or_default();
    grammar
        .tokens
        .iter()
        .map(|(&id, token)| {
            let matched = matched_pattern(grammar, id, token);
            let automaton = token_automaton(&matched);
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
        .collect()
}

type Automaton = (SymbolId, Option<DfaPattern>, i16, bool);

/// Tokens below precedence zero that can begin with a separator. A token of
/// higher precedence behind the separators can take their text.
pub(super) fn spaced_tokens(grammar: &Grammar) -> BTreeSet<SymbolId> {
    let metadata = grammar.lexical_metadata.values();
    if metadata
        .clone()
        .any(|m| m.lexical_priority == SEPARATOR_PRIORITY)
        && metadata
            .clone()
            .any(|m| band(m.lexical_priority) < 0 && m.lexical_priority != SEPARATOR_PRIORITY)
    {
        spaced(&automata(grammar))
    } else {
        BTreeSet::new()
    }
}

fn spaced(tokens: &[Automaton]) -> BTreeSet<SymbolId> {
    let (separators, others): (Vec<_>, Vec<_>) = tokens
        .iter()
        .filter_map(|(id, dfa, rank, _)| Some((*id, dfa.as_ref()?, *rank)))
        .filter(|(_, _, rank)| band(*rank) < 0)
        .partition(|(_, _, rank)| *rank == SEPARATOR_PRIORITY);
    let begins = |token: &DfaPattern, separator| {
        // `pair_states` lists only texts that can still match its first argument.
        pair_states(token, separator)
            .is_some_and(|mut states| states.any(|(_, separates)| separates))
    };
    others
        .into_iter()
        .filter(|(_, dfa, _)| {
            separators
                .iter()
                .any(|(_, separator, _)| begins(dfa, separator))
        })
        .map(|(id, ..)| id)
        .collect()
}

/// List the tokens that Tree-sitter would lex as the word token `word` first.
///
/// These start with a letter or `_`, match nothing that `word` does not match,
/// and win a tie against it. Of several such tokens that match the same text,
/// only the preferred one counts. Any other token that is preferred to `word`
/// is therefore also preferred to each of these.
pub fn keywords(grammar: &Grammar, word: SymbolId) -> BTreeSet<SymbolId> {
    let tokens = automata(grammar);
    let Some((_, Some(word_dfa), word_rank, _)) = tokens.iter().find(|(id, ..)| *id == word) else {
        return BTreeSet::new();
    };
    let preference = |id: SymbolId, rank: i16| (Reverse(rank), id);
    let mut candidates: Vec<_> = tokens
        .iter()
        .filter_map(|(id, dfa, rank, _)| Some((*id, dfa.as_ref()?, *rank)))
        .filter(|(id, dfa, rank)| {
            let alphabetic = |byte: u8| byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80;
            preference(*id, *rank) < preference(word, *word_rank)
                && (0..=u8::MAX)
                    .filter(|byte| !DfaPattern::is_dead(dfa.next(dfa.start(), *byte)))
                    .all(alphabetic)
                && pair_states(dfa, word_dfa)
                    .is_some_and(|mut states| states.all(|(ends, word_ends)| !ends || word_ends))
        })
        .collect();
    candidates.sort_unstable_by_key(|(id, _, rank)| preference(*id, *rank));
    let mut found = BTreeSet::new();
    for (index, (id, dfa, _)) in candidates.iter().enumerate() {
        let shadowed = candidates.iter().take(index).any(|(_, other, _)| {
            pair_states(dfa, other).is_none_or(|mut states| states.any(|(a, b)| a && b))
        });
        if !shadowed {
            found.insert(*id);
        }
    }
    found
}

/// For every text that can still match `left`, whether it matches `left` and
/// whether it matches `right`. `None` if that takes too long to list.
fn pair_states(
    left: &DfaPattern,
    right: &DfaPattern,
) -> Option<impl Iterator<Item = (bool, bool)>> {
    let start = (left.start(), right.start());
    let mut seen = FxHashSet::from_iter([start]);
    let mut pending = vec![start];
    let bytes = left.runs_with(right);
    while let Some((a, b)) = pending.pop() {
        for &byte in &bytes {
            let next = (left.next(a, byte), right.next(b, byte));
            if !DfaPattern::is_dead(next.0) && seen.insert(next) {
                if seen.len() > MAX_PAIR_STATES {
                    return None;
                }
                pending.push(next);
            }
        }
    }
    let ends = move |(a, b)| (left.matches(a), right.matches(b));
    let states: Vec<_> = seen.into_iter().map(ends).collect();
    Some(states.into_iter())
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
    let mut seen = FxHashSet::from_iter([start]);
    let mut pending = vec![start];
    let bytes = added.runs_with(present);
    while let Some((left, right, left_matched, right_matched)) = pending.pop() {
        if *budget == 0 || seen.len() > MAX_PAIR_STATES {
            return true;
        }
        *budget -= 1;
        for &byte in &bytes {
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
    fn test_keywords_are_the_preferred_words() {
        let mut grammar = Grammar::new("keywords".into());
        token(&mut grammar, 9, TokenPattern::Regex("[a-z]+".into()), 0);
        for (id, pattern, priority) in [
            (1, "true|false", 1), // several words are one keyword
            (2, "true", 1),       // `t1` is preferred for the same text
            (3, "on", 1),
            (4, "off", -1),   // the word is preferred
            (5, "=", 1),      // no letter
            (6, "x1", 1),     // no word
            (7, "[a-z]:", 1), // no word either
        ] {
            token(
                &mut grammar,
                id,
                TokenPattern::Regex(pattern.into()),
                priority,
            );
        }
        let ids = |ids: &[u16]| ids.iter().copied().map(SymbolId).collect::<BTreeSet<_>>();
        assert_eq!(keywords(&grammar, SymbolId(9)), ids(&[1, 3]));
        // Without an automaton for the word there is nothing to compare.
        assert_eq!(keywords(&grammar, SymbolId(10)), ids(&[]));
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
