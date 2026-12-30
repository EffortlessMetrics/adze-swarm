//! Which authored patterns of an imported grammar are keywords.
//!
//! Tree-sitter reads a keyword with the word token, so a keyword never matches
//! the start of a longer word. It decides by what a token matches and not by
//! how it is written: `/[iI][nN]/` is a keyword like `'in'`. This module
//! follows `identify_keywords` in `tree-sitter-generate`.

use super::dfa::DfaPattern;
use super::interference::{band, token_automaton};
use super::{LONGEST_MATCH_PREFIX, matched_pattern, word_terminal};
use adze_ir::{Grammar, SymbolId, TokenPattern};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Pairs of automaton states to visit for one pair of tokens. Beyond that, the
/// pattern stays without a boundary.
const MAX_PAIR_STATES: usize = 1 << 14;

struct Lexeme {
    automaton: DfaPattern,
    live: Vec<bool>,
    priority: i16,
    authored: bool,
}

impl Lexeme {
    fn is_live(&self, state: u16) -> bool {
        self.live.get(usize::from(state)).copied().unwrap_or(false)
    }

    /// Whether every match starts with a letter or `_`. The word decides about
    /// letters outside ASCII, because a keyword matches nothing else.
    fn starts_like_a_word(&self) -> bool {
        let start = self.automaton.start();
        (0..0x80u8)
            .filter(|byte| self.is_live(self.automaton.next(start, *byte)))
            .all(|byte| byte.is_ascii_alphabetic() || byte == b'_')
    }
}

/// How one token relates to another. The names are those of Tree-sitter's
/// `TokenConflictStatus`. Each fact is about the first token of the pair.
#[derive(Debug, Default, PartialEq, Eq)]
struct Relation {
    matches_prefix: bool,
    matches_continuation: bool,
    /// Both match the same text, and the first token is preferred.
    matches_same_string: bool,
    matches_different_string: bool,
}

pub(super) struct Keywords {
    lexemes: BTreeMap<SymbolId, Lexeme>,
    word: SymbolId,
    /// Tokens that match only words, literals included.
    candidates: BTreeSet<SymbolId>,
}

impl Keywords {
    /// `None` if the grammar has no authored pattern that matches only words.
    pub(super) fn new(grammar: &Grammar) -> Option<Self> {
        let word = word_terminal(grammar)?;
        let authored = |pattern: &TokenPattern| match pattern {
            TokenPattern::Regex(text) => is_authored(text),
            TokenPattern::String(_) => false,
        };
        let others = |id: &SymbolId| *id != word;
        let mut patterns = grammar.tokens.iter().filter(|(id, _)| others(id));
        if !patterns.any(|(_, token)| authored(&token.pattern)) {
            return None;
        }
        let lexemes: BTreeMap<_, _> = grammar
            .tokens
            .iter()
            .filter_map(|(&id, token)| {
                let automaton = token_automaton(&matched_pattern(grammar, id, token))?;
                let lexeme = Lexeme {
                    live: automaton.live_states(),
                    automaton,
                    priority: grammar.lexical_metadata_for(id).lexical_priority,
                    authored: authored(&token.pattern),
                };
                Some((id, lexeme))
            })
            .collect();
        let word_lexeme = lexemes.get(&word)?;
        let candidates: BTreeSet<_> = lexemes
            .iter()
            .filter(|(id, lexeme)| {
                others(id)
                    && lexeme.starts_like_a_word()
                    && relation((**id, lexeme), (word, word_lexeme)).is_some_and(|relation| {
                        relation.matches_same_string && !relation.matches_different_string
                    })
            })
            .map(|(id, _)| *id)
            .collect();
        let found = candidates
            .iter()
            .any(|id| lexemes.get(id).is_some_and(|lexeme| lexeme.authored));
        found.then_some(Self {
            lexemes,
            word,
            candidates,
        })
    }

    /// The authored patterns among the candidates, without those that a
    /// preferred candidate also matches.
    fn patterns(&self) -> impl Iterator<Item = (SymbolId, &Lexeme)> {
        let candidates = || {
            self.lexemes
                .iter()
                .map(|(id, lexeme)| (*id, lexeme))
                .filter(|(id, _)| self.candidates.contains(id))
        };
        candidates().filter(move |&(id, lexeme)| {
            lexeme.authored
                && candidates().all(|other| {
                    other.0 == id
                        || relation(other, (id, lexeme))
                            .is_some_and(|relation| !relation.matches_same_string)
                })
        })
    }

    /// Patterns that can become keywords, whatever the lexer modes are.
    pub(super) fn possible(&self) -> BTreeSet<SymbolId> {
        self.patterns().map(|(id, _)| id).collect()
    }

    /// Each keyword pattern with the length of its longest match. `modes` are
    /// the tokens that each lexer mode offers.
    ///
    /// A pattern is left out if reading the word in its place would change
    /// what the lexer decides about another token of the same mode.
    pub(super) fn select<'m>(
        &self,
        modes: impl Iterator<Item = &'m BTreeSet<SymbolId>> + Clone,
    ) -> BTreeMap<SymbolId, usize> {
        let Some(word) = self.lexemes.get(&self.word) else {
            return BTreeMap::new();
        };
        let patterns = self.patterns();
        patterns
            .filter(|&(id, lexeme)| {
                let beside: BTreeSet<_> = modes
                    .clone()
                    .filter(|mode| mode.contains(&id) && !mode.contains(&self.word))
                    .flatten()
                    .filter(|other| !self.candidates.contains(other))
                    .collect();
                beside.into_iter().all(|other| {
                    self.lexemes.get(other).is_some_and(|rival| {
                        let own = relation((id, lexeme), (*other, rival));
                        own.is_some() && own == relation((self.word, word), (*other, rival))
                    })
                })
            })
            .map(|(id, lexeme)| (id, lexeme.automaton.max_length))
            .collect()
    }
}

/// The importer keeps an authored pattern in a capture group.
fn is_authored(pattern: &str) -> bool {
    pattern
        .strip_prefix(LONGEST_MATCH_PREFIX)
        .and_then(|text| regex_syntax::Parser::new().parse(text).ok())
        .is_some_and(|hir| hir.properties().explicit_captures_len() > 0)
}

/// `compute_conflict_status` for the first of two tokens, or `None` if the
/// comparison takes too long.
fn relation(first: (SymbolId, &Lexeme), second: (SymbolId, &Lexeme)) -> Option<Relation> {
    let ((first_id, first), (second_id, second)) = (first, second);
    let (first_band, second_band) = (band(first.priority), band(second.priority));
    let wins_tie = match first.priority.cmp(&second.priority) {
        std::cmp::Ordering::Equal => first_id < second_id,
        order => order.is_gt(),
    };
    let mut relation = Relation::default();
    let start = (first.automaton.start(), second.automaton.start());
    let mut seen = HashSet::from([start]);
    let mut pending = vec![start];
    while let Some((left, right)) = pending.pop() {
        if seen.len() > MAX_PAIR_STATES {
            return None;
        }
        if !second.is_live(right) {
            relation.matches_different_string = true;
            continue;
        }
        if !first.is_live(left) {
            continue;
        }
        let (left_ends, right_ends) = (
            first.automaton.matches(left),
            second.automaton.matches(right),
        );
        relation.matches_same_string |= left_ends && right_ends && wins_tie;
        // The token that ends here, or the preferred one if both do.
        let left_completed = left_ends && (!right_ends || wins_tie);
        for byte in 0..=u8::MAX {
            let next = (
                first.automaton.next(left, byte),
                second.automaton.next(right, byte),
            );
            let (left_dead, right_dead) = (!first.is_live(next.0), !second.is_live(next.1));
            if left_dead && right_dead {
                continue;
            }
            if left_completed && left_dead {
                relation.matches_prefix |= second_band < first_band;
            } else if right_ends && !left_completed && right_dead {
                relation.matches_continuation |= first_band >= second_band;
            }
            if seen.insert(next) {
                pending.push(next);
            }
        }
    }
    Some(relation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::Token;

    /// The keyword patterns among `patterns`, which the importer captures, and
    /// the length of each. Every mode offers all of them but the word.
    fn keywords(word: &str, patterns: &[&str]) -> Vec<(usize, usize)> {
        let mut grammar = Grammar::new("keywords".into());
        let captured = std::iter::once(&word).chain(patterns);
        for (id, pattern) in (0u16..).zip(captured) {
            let pattern = TokenPattern::Regex(format!("{LONGEST_MATCH_PREFIX}({pattern})"));
            let name = format!("t{id}");
            let fragile = false;
            // The word comes last, so that it loses every tie.
            let id = SymbolId(if id == 0 { 100 } else { id });
            grammar.tokens.insert(
                id,
                Token {
                    name,
                    pattern,
                    fragile,
                },
            );
        }
        grammar.word_token = Some(SymbolId(100));
        let mut mode: BTreeSet<_> = grammar.tokens.keys().copied().collect();
        mode.remove(&SymbolId(100));
        let found = Keywords::new(&grammar);
        let found = found.map(|keywords| keywords.select(std::iter::once(&mode)));
        let found = found.into_iter().flatten();
        found
            .map(|(id, length)| (usize::from(id.0) - 1, length))
            .collect()
    }

    #[test]
    fn patterns_that_match_only_words_are_keywords() {
        assert_eq!(keywords("[a-zA-Z_]+", &["[iI][nN]", "[0-9]+"]), [(0, 2)]);
        assert_eq!(
            keywords("[a-z]+", &["no+", "set|as"]),
            [(0, usize::MAX), (1, 3)]
        );
        // Not a word: it can hold a digit, or start with something else.
        assert_eq!(keywords("[a-z]+", &["x[0-9]?"]), []);
        assert_eq!(keywords("[a-z$]+", &["[$]in"]), []);
    }

    #[test]
    fn only_the_preferred_of_two_patterns_for_one_text_is_a_keyword() {
        assert_eq!(keywords("[a-z]+", &["i[a-z]", "in"]), [(0, 2)]);
    }

    #[test]
    fn a_pattern_beside_a_rival_that_only_the_word_meets_is_no_keyword() {
        // `word1` is a rival of the pattern only after `no`, but it can cut
        // any word short.
        assert_eq!(keywords("[a-zA-Z]+", &["no+", "[a-z]+[0-9]+"]), []);
    }
}
