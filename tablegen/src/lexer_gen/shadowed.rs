//! Find tokens that the generated lexer can never return.

use super::dfa::DfaPattern;
use super::{
    CandidatePattern, LONGEST_MATCH_PREFIX, LexCandidate, ascii_shorthand_classes,
    build_mode_candidates, word_terminal,
};
use adze_glr_core::ParseTable;
use adze_ir::{Grammar, SymbolId, TokenPattern};
use regex_syntax::hir::{Hir, HirKind};
use std::collections::{BTreeMap, BTreeSet};

/// List each literal that loses to a pattern wherever the parser allows it.
///
/// A literal is listed with the patterns that beat it. In every lexer mode
/// that offers the literal, one of them reads at least the same text and wins
/// an equal match by priority or symbol index. A literal that can match in
/// some mode is left out, and so is one that no mode offers. Two literals with
/// the same text are not compared.
///
/// A pattern is listed in the same way if an equal pattern always beats it.
#[doc(hidden)]
pub fn shadowed_literals(
    grammar: &Grammar,
    parse_table: &ParseTable,
) -> crate::Result<BTreeMap<SymbolId, BTreeSet<SymbolId>>> {
    let columns = &parse_table.symbol_to_index;
    let modes = build_mode_candidates(
        grammar,
        columns,
        Some(parse_table),
        word_terminal(grammar),
        None,
    )?;
    let mut literals = BTreeMap::new();
    let mut patterns = BTreeMap::new();
    let mut texts = BTreeMap::new();
    for (&id, token) in &grammar.tokens {
        let Some(column) = columns.get(&id).and_then(|&it| u16::try_from(it).ok()) else {
            continue;
        };
        match literal_text(&token.pattern) {
            Some(text) => {
                literals.insert(column, (id, text));
            }
            None => {
                patterns.insert(column, (id, automaton(&token.pattern)));
                texts.insert(column, (id, &token.pattern));
            }
        }
    }

    // `None` marks a token that can match in at least one mode.
    let mut found: BTreeMap<SymbolId, Option<BTreeSet<SymbolId>>> = BTreeMap::new();
    for mode in modes.values() {
        for token in &mode.eligible {
            let (id, winner) = if let Some((id, text)) = literals.get(&token.symbol_index) {
                let winner = mode.eligible.iter().find_map(|other| {
                    let (winner, automaton) = patterns.get(&other.symbol_index)?;
                    (wins_tie(other, token) && reads(automaton.as_ref()?, text)).then_some(*winner)
                });
                (id, winner)
            } else if let Some((id, pattern)) = texts.get(&token.symbol_index) {
                let winner = mode.eligible.iter().find_map(|other| {
                    let (winner, other_pattern) = texts.get(&other.symbol_index)?;
                    (outranks(other, token) && pattern == other_pattern).then_some(*winner)
                });
                (id, winner)
            } else {
                continue;
            };
            let winners = found.entry(*id).or_insert_with(|| Some(BTreeSet::new()));
            match (winner, winners.as_mut()) {
                (Some(winner), Some(winners)) => {
                    winners.insert(winner);
                }
                _ => *winners = None,
            }
        }
    }
    Ok(found
        .into_iter()
        .filter_map(|(token, winners)| Some((token, winners?)))
        .collect())
}

/// Whether the generated lexer prefers `pattern` when both read the same text.
fn wins_tie(pattern: &LexCandidate, literal: &LexCandidate) -> bool {
    // This number matcher refuses a number that touches a name, so a shorter
    // literal can match.
    !matches!(pattern.pattern, CandidatePattern::DecimalNumber) && outranks(pattern, literal)
}

/// Whether `first` wins an equal match by priority or symbol index.
fn outranks(first: &LexCandidate, second: &LexCandidate) -> bool {
    // An immediate token is not offered after whitespace.
    if first.metadata.immediate && !second.metadata.immediate {
        return false;
    }
    let (rank, other) = (
        first.metadata.lexical_priority,
        second.metadata.lexical_priority,
    );
    rank > other || (rank == other && first.symbol_index < second.symbol_index)
}

/// Whether the pattern reads at least `text`, whatever comes after it.
fn reads(automaton: &DfaPattern, text: &[u8]) -> bool {
    let end = text.iter().fold(automaton.start(), |state, &byte| {
        automaton.next(state, byte)
    });
    automaton.matches(end)
}

fn automaton(pattern: &TokenPattern) -> Option<DfaPattern> {
    let TokenPattern::Regex(text) = pattern else {
        return None;
    };
    // The matcher for this spelling also starts at an underscore.
    let text = if super::is_unicode_identifier(pattern) {
        r"[_\p{XID_Start}][_\p{XID_Continue}]*"
    } else {
        text
    };
    DfaPattern::lower(&ascii_shorthand_classes(text)?)
}

/// The text of a token that can only match one string.
fn literal_text(pattern: &TokenPattern) -> Option<Vec<u8>> {
    let text = match pattern {
        TokenPattern::String(text) => return Some(text.as_bytes().to_vec()),
        TokenPattern::Regex(text) => text,
    };
    let text = text.strip_prefix(LONGEST_MATCH_PREFIX).unwrap_or(text);
    let hir = regex_syntax::Parser::new().parse(text).ok()?;
    let mut hir: &Hir = &hir;
    while let HirKind::Capture(group) = hir.kind() {
        hir = &group.sub;
    }
    match hir.kind() {
        HirKind::Literal(literal) => Some(literal.0.to_vec()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
    use adze_ir::{LexicalMetadata, builder::GrammarBuilder};

    type Declared<'a> = (&'a str, &'a TokenPattern, &'a LexicalMetadata);

    const IMMEDIATE: LexicalMetadata = LexicalMetadata {
        immediate: true,
        lexical_priority: 0,
    };

    /// The shadowed tokens of `s -> first | second`, by name.
    fn shadowed(first: Declared<'_>, second: Declared<'_>) -> Vec<String> {
        let mut grammar = GrammarBuilder::new("g")
            .token(first.0, "1")
            .token(second.0, "2")
            .rule("s", vec![first.0])
            .rule("s", vec![second.0])
            .start("s")
            .build();
        for (name, pattern, metadata) in [first, second] {
            let (&id, token) = grammar
                .tokens
                .iter_mut()
                .find(|(_, token)| token.name == name)
                .unwrap();
            token.pattern = pattern.clone();
            grammar.set_lexical_metadata(id, metadata.clone());
        }
        let sets = FirstFollowSets::compute(&grammar).unwrap();
        let table = build_lr1_automaton(&grammar, &sets).unwrap();
        let found = shadowed_literals(&grammar, &table).unwrap();
        found
            .keys()
            .map(|id| grammar.tokens[id].name.clone())
            .collect()
    }

    fn regex(pattern: &str) -> TokenPattern {
        TokenPattern::Regex(pattern.to_owned())
    }

    fn pattern_first(pattern: &str, text: &str) -> bool {
        let pattern = regex(pattern);
        let literal = TokenPattern::String(text.to_owned());
        let plain = &LexicalMetadata::default();
        !shadowed(("n", &pattern, plain), ("t", &literal, plain)).is_empty()
    }

    #[test]
    fn test_only_a_pattern_that_always_reads_the_text_shadows_it() {
        assert!(pattern_first("[a-z]+", "true"));
        assert!(pattern_first(r"\p{XID_Start}\p{XID_Continue}*", "_"));
        assert!(pattern_first(r"[a-zA-Z_]\w*", "_x1"));
        assert!(pattern_first("[0-9]", "0"));
        assert!(!pattern_first("[a-z]+", "True"));
        assert!(!pattern_first("[a-z]+", "true-ish"));
        // A lazy pattern stops after one letter, and so does a class.
        assert!(!pattern_first("[a-z]+?", "true"));
        assert!(!pattern_first("[a-z]", "true"));
        // It needs a closing quote, which need not follow.
        assert!(!pattern_first(r#""[^"]*""#, "\""));
    }

    #[test]
    fn test_a_number_that_refuses_a_following_name_leaves_the_literal() {
        // `1abc` is `1` to the literal and nothing to the number.
        assert!(!pattern_first(r"(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?", "1"));
    }

    #[test]
    fn test_order_and_priority_decide_an_equal_match() {
        let plain = &LexicalMetadata::default();
        let above = &LexicalMetadata {
            immediate: false,
            lexical_priority: 1,
        };
        let (name, text) = (&regex("[a-z]+"), &TokenPattern::String("true".into()));
        // Whether the text is shadowed below the name, and above it.
        let order = |name_rank, text_rank| {
            (
                !shadowed(("n", name, name_rank), ("t", text, text_rank)).is_empty(),
                !shadowed(("t", text, text_rank), ("n", name, name_rank)).is_empty(),
            )
        };
        assert_eq!(order(plain, plain), (true, false));
        assert_eq!(order(plain, above), (false, false));
        assert_eq!(order(above, plain), (true, true));
        // The name is not offered after whitespace, where the text can match.
        assert_eq!(order(&IMMEDIATE, plain), (false, false));
        assert_eq!(order(&IMMEDIATE, &IMMEDIATE), (true, false));
    }

    #[test]
    fn test_the_first_of_two_equal_patterns_shadows_the_other() {
        let plain = &LexicalMetadata::default();
        for pattern in ["[a-z]", r"(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?"] {
            let pattern = &regex(pattern);
            assert_eq!(
                shadowed(("n", pattern, plain), ("m", pattern, plain)),
                ["m"]
            );
            assert!(shadowed(("n", pattern, &IMMEDIATE), ("m", pattern, plain)).is_empty());
        }
        let (one, two) = (&regex("[a-z]"), &regex("[a-y]"));
        assert!(shadowed(("n", one, plain), ("m", two, plain)).is_empty());
    }

    #[test]
    fn test_a_pattern_with_one_match_counts_as_text() {
        let plain = &LexicalMetadata::default();
        let name = &regex("[a-z]+");
        for text in ["true", "(true)", "(?-U)(?:true)"] {
            let text = &regex(text);
            assert_eq!(shadowed(("n", name, plain), ("t", text, plain)), ["t"]);
        }
        // Two spellings of the same text are not an identifier and a keyword.
        let second = &TokenPattern::String("true".into());
        assert!(shadowed(("n", &regex("true"), plain), ("t", second, plain)).is_empty());
    }
}
