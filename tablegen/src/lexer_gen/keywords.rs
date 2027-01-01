//! Which authored patterns of an imported grammar are keywords.
//!
//! Tree-sitter reads a keyword with the word token, so a keyword never matches
//! the start of a longer word. It decides by what a token matches and not by
//! how it is written: `/[iI][nN]/` is a keyword like `'in'`. This module
//! follows `identify_keywords` in `tree-sitter-generate`.
//!
//! The choice depends on the declared preference between two tokens, and it
//! then changes that preference. The grammar therefore keeps the declared
//! priorities, and [`ranks`] derives the others.

use super::dfa::DfaPattern;
use super::interference::{band, token_automaton};
use super::{LEXICAL_PRECEDENCE_STEP, LONGEST_MATCH_PREFIX, matched_pattern, word_terminal};
use adze_ir::{Grammar, SEPARATOR_PRIORITY, SymbolId, TokenPattern};
use rustc_hash::FxHashSet;
use std::collections::{BTreeMap, BTreeSet};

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
    /// `None` if the grammar is not an imported one with a word token.
    pub(super) fn new(grammar: &Grammar) -> Option<Self> {
        let word = imported_word(grammar)?;
        let authored = |pattern: &TokenPattern| match pattern {
            TokenPattern::Regex(text) => is_authored(text),
            TokenPattern::String(_) => false,
        };
        let others = |id: &SymbolId| *id != word;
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
        let candidates = lexemes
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
        Some(Self {
            lexemes,
            word,
            candidates,
        })
    }

    /// The candidates without those that a preferred candidate also matches.
    fn preferred(&self) -> impl Iterator<Item = (SymbolId, &Lexeme)> {
        let candidates = || {
            self.lexemes
                .iter()
                .map(|(id, lexeme)| (*id, lexeme))
                .filter(|(id, _)| self.candidates.contains(id))
        };
        candidates().filter(move |&(id, lexeme)| {
            candidates().all(|other| {
                other.0 == id
                    || relation(other, (id, lexeme))
                        .is_some_and(|relation| !relation.matches_same_string)
            })
        })
    }

    /// Patterns that can become keywords, whatever the lexer modes are.
    pub(super) fn possible(&self) -> BTreeSet<SymbolId> {
        let patterns = self.preferred().filter(|(_, lexeme)| lexeme.authored);
        patterns.map(|(id, _)| id).collect()
    }

    /// Whether a token matches only words, so that it is read as a keyword or
    /// else can match the start of a longer word.
    pub(super) fn is_candidate(&self, id: SymbolId) -> bool {
        self.candidates.contains(&id)
    }

    pub(super) fn word(&self) -> SymbolId {
        self.word
    }

    /// The length of the longest match of an authored pattern.
    pub(super) fn longest(&self, id: SymbolId) -> Option<usize> {
        let lexeme = self.lexemes.get(&id)?;
        lexeme.authored.then_some(lexeme.automaton.max_length)
    }

    /// The keywords. `modes` are the tokens that each lexer mode offers.
    ///
    /// A token is left out if reading the word in its place would change
    /// what the lexer decides about another token of the same mode.
    pub(super) fn select<'m>(
        &self,
        modes: impl Iterator<Item = &'m BTreeSet<SymbolId>> + Clone,
    ) -> BTreeSet<SymbolId> {
        let Some(word) = self.lexemes.get(&self.word) else {
            return BTreeSet::new();
        };
        let of_word: BTreeMap<_, _> = self
            .lexemes
            .iter()
            .map(|(id, rival)| (*id, relation((self.word, word), (*id, rival))))
            .collect();
        self.preferred()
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
                        own.is_some() && of_word.get(other) == Some(&own)
                    })
                })
            })
            .map(|(id, _)| id)
            .collect()
    }
}

/// Pairs of a keyword and another token that the word does not relate to in the
/// same way. If a parser state offers both without the word, Tree-sitter does
/// not take the first one as a keyword. Dart's `as` is none beside `async*`.
///
/// A token in `nullable` is no rival. Adze's lexer returns no empty tokens, so
/// only Adze offers what follows such a token beside it.
pub fn keyword_rivals(grammar: &Grammar, nullable: &[SymbolId]) -> BTreeSet<(SymbolId, SymbolId)> {
    let Some(keywords) = Keywords::new(grammar) else {
        return BTreeSet::new();
    };
    let Some(word) = keywords.lexemes.get(&keywords.word) else {
        return BTreeSet::new();
    };
    let own: Vec<_> = keywords.preferred().collect();
    let mut rivals = BTreeSet::new();
    for &other in grammar.tokens.keys() {
        if other == keywords.word || keywords.is_candidate(other) || nullable.contains(&other) {
            continue;
        }
        let rival = keywords.lexemes.get(&other);
        let related = |token| rival.and_then(|rival| relation(token, (other, rival)));
        let of_word = related((keywords.word, word));
        for &(id, lexeme) in &own {
            let relation = related((id, lexeme));
            if relation.is_none() || relation != of_word {
                rivals.insert((id, other));
            }
        }
    }
    rivals
}

/// The word token, if the grammar is an imported one. Only the importer puts
/// a pattern in a group.
pub(super) fn imported_word(grammar: &Grammar) -> Option<SymbolId> {
    let word = word_terminal(grammar)?;
    let pattern = &grammar.tokens.get(&word)?.pattern;
    matches!(pattern, TokenPattern::Regex(text) if is_authored(text)).then_some(word)
}

/// The lexical priority of every token once `keywords` are read as `word`.
///
/// Tree-sitter reads a keyword as the word token first. A token that is
/// preferred to the word is therefore preferred to every keyword, however
/// early or literal the keyword is. PHP reads `true` that way.
pub(super) fn ranks(
    grammar: &Grammar,
    word: SymbolId,
    keywords: &BTreeSet<SymbolId>,
) -> BTreeMap<SymbolId, i16> {
    let step = LEXICAL_PRECEDENCE_STEP;
    // A tie moves the priority by less than half a step.
    let level = |priority: i16| (priority + step / 2).div_euclid(step) * step;
    // Leave room between two ranks for the keywords.
    let spread = |priority: i16| level(priority) + (priority - level(priority)) * 4;
    let declared = grammar.lexical_metadata_for(word).lexical_priority;
    let rank = |id: SymbolId| match grammar.lexical_metadata_for(id).lexical_priority {
        SEPARATOR_PRIORITY => SEPARATOR_PRIORITY,
        _ if keywords.contains(&id) => spread(declared) + 1,
        priority => spread(priority) + 2 * i16::from(priority == declared && id < word),
    };
    grammar.tokens.keys().map(|&id| (id, rank(id))).collect()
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
    let mut seen = FxHashSet::from_iter([start]);
    let mut pending = vec![start];
    let bytes = first.automaton.runs_with(&second.automaton);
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
        for &byte in &bytes {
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
        let Some(keywords) = Keywords::new(&grammar) else {
            return Vec::new();
        };
        let found = keywords.select(std::iter::once(&mode)).into_iter();
        found
            .filter_map(|id| Some((usize::from(id.0) - 1, keywords.longest(id)?)))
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
    fn keywords_rank_just_above_the_word() {
        let mut grammar = Grammar::new("ranks".into());
        for (id, pattern, priority) in [
            (1, "x+", 0),
            (2, "[a-z]", 0),
            (3, "in", 2),
            (4, "[0-9]", LEXICAL_PRECEDENCE_STEP),
            (5, "[a-z]+", 0),
            (6, " ", SEPARATOR_PRIORITY),
            (7, "[0-9]+", 1),
        ] {
            let token = Token {
                name: format!("t{id}"),
                pattern: TokenPattern::Regex(format!("{LONGEST_MATCH_PREFIX}({pattern})")),
                fragile: false,
            };
            grammar.tokens.insert(SymbolId(id), token);
            let metadata = adze_ir::LexicalMetadata {
                immediate: false,
                lexical_priority: priority,
            };
            grammar.set_lexical_metadata(SymbolId(id), metadata);
        }
        grammar.word_token = Some(SymbolId(5));
        let found = Keywords::new(&grammar).unwrap();
        let selected = found.select(std::iter::empty());
        assert_eq!(selected, BTreeSet::from([SymbolId(1), SymbolId(3)]));
        let ranks = ranks(&grammar, SymbolId(5), &selected);
        let step = LEXICAL_PRECEDENCE_STEP;
        // `t2` beats the word, and with it every keyword.
        assert_eq!(
            ranks.into_values().collect::<Vec<_>>(),
            [1, 2, 1, step, 0, SEPARATOR_PRIORITY, 4]
        );
    }

    #[test]
    fn a_pattern_beside_a_rival_that_only_the_word_meets_is_no_keyword() {
        // `word1` is a rival of the pattern only after `no`, but it can cut
        // any word short.
        assert_eq!(keywords("[a-zA-Z]+", &["no+", "[a-z]+[0-9]+"]), []);
    }

    #[test]
    fn a_longer_token_that_begins_like_a_keyword_is_its_rival() {
        let mut grammar = Grammar::new("rivals".into());
        for (id, pattern) in [
            (1, "as"),
            (2, "if"),
            (3, "async\\*"),
            (4, "="),
            (5, "[a-z]+"),
        ] {
            let token = Token {
                name: format!("t{id}"),
                pattern: TokenPattern::Regex(format!("{LONGEST_MATCH_PREFIX}({pattern})")),
                fragile: false,
            };
            grammar.tokens.insert(SymbolId(id), token);
        }
        grammar.word_token = Some(SymbolId(5));
        // Only `as` meets `async*` in another way than the word does, and
        // nothing meets `=`. Tree-sitter leaves out the same words for Dart.
        let expected = BTreeSet::from([(SymbolId(1), SymbolId(3))]);
        assert_eq!(keyword_rivals(&grammar, &[]), expected);
        // If the rival can be empty, only Adze offers the two together.
        assert_eq!(keyword_rivals(&grammar, &[SymbolId(3)]), BTreeSet::new());
    }
}
