// Grammar analyzer for the adze playground

use crate::{AnalysisResult, Conflict, ConflictKind, GrammarStats, Suggestion, SuggestionLevel};
use adze_glr_core::conflict_inspection::{ConflictType, count_conflicts};
use adze_glr_core::{FirstFollowSets, build_lr1_automaton};
use adze_ir::{Grammar, Symbol, SymbolId};
use anyhow::{Context, Result};
use std::collections::HashSet;

/// Analyze a grammar and return insights
pub fn analyze_grammar(grammar: &Grammar) -> Result<AnalysisResult> {
    let stats = compute_stats(grammar);
    let (conflicts, failure) = match detect_conflicts(grammar) {
        Ok(conflicts) => (conflicts, None),
        Err(error) => (vec![], Some(error)),
    };
    let mut suggestions = generate_suggestions(grammar, &stats, &conflicts);
    if let Some(error) = failure {
        // An empty list would otherwise read as "no conflicts".
        suggestions.push(Suggestion {
            level: SuggestionLevel::Error,
            message: format!("Conflicts were not checked: {error:#}"),
            rule: None,
        });
    }

    Ok(AnalysisResult {
        grammar_stats: stats,
        conflicts,
        ambiguities: vec![],
        suggestions,
    })
}

fn compute_stats(grammar: &Grammar) -> GrammarStats {
    let mut total_rule_length = 0;
    let mut max_rule_length = 0;
    let mut nullable_rules = 0;
    let mut left_recursive_rules = 0;
    let mut right_recursive_rules = 0;

    // Count terminals and non-terminals
    let mut terminals = HashSet::new();
    let mut nonterminals = HashSet::new();

    let mut rule_count = 0;

    for (symbol_id, rules) in &grammar.rules {
        nonterminals.insert(symbol_id.0.to_string());
        for rule in rules {
            let rule_length = rule.rhs.len();
            total_rule_length += rule_length;
            max_rule_length = max_rule_length.max(rule_length);
            rule_count += 1;

            // Check for nullable rules
            if rule.rhs.is_empty() {
                nullable_rules += 1;
            }

            // Check for left recursion
            if let Some(first) = rule.rhs.first()
                && is_left_recursive(symbol_id, first)
            {
                left_recursive_rules += 1;
            }

            // Check for right recursion
            if let Some(last) = rule.rhs.last()
                && is_right_recursive(symbol_id, last)
            {
                right_recursive_rules += 1;
            }

            // Collect terminals
            for symbol in &rule.rhs {
                collect_terminals(symbol, &mut terminals);
            }
        }
    }

    let terminal_count = terminals.len();
    let nonterminal_count = nonterminals.len();

    let avg_rule_length = if rule_count == 0 {
        0.0
    } else {
        total_rule_length as f64 / rule_count as f64
    };

    GrammarStats {
        rule_count,
        terminal_count,
        nonterminal_count,
        max_rule_length,
        avg_rule_length,
        nullable_rules,
        left_recursive_rules,
        right_recursive_rules,
    }
}

#[allow(dead_code)]
fn count_symbols(symbol: &Symbol) -> usize {
    match symbol {
        Symbol::Terminal(_) | Symbol::NonTerminal(_) | Symbol::External(_) | Symbol::Epsilon => 1,
        Symbol::Sequence(seq) | Symbol::Choice(seq) => seq.iter().map(count_symbols).sum(),
        Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
            count_symbols(inner)
        }
    }
}

#[allow(dead_code)]
fn is_nullable(symbol: &Symbol) -> bool {
    match symbol {
        Symbol::Terminal(_) | Symbol::NonTerminal(_) | Symbol::External(_) => false,
        Symbol::Epsilon | Symbol::Optional(_) | Symbol::Repeat(_) => true,
        Symbol::RepeatOne(_) => false,
        Symbol::Sequence(seq) => seq.iter().all(is_nullable),
        Symbol::Choice(choices) => choices.iter().any(is_nullable),
    }
}

fn is_left_recursive(rule_symbol: &SymbolId, symbol: &Symbol) -> bool {
    match symbol {
        Symbol::NonTerminal(name) => name == rule_symbol,
        Symbol::Sequence(seq) => seq
            .first()
            .is_some_and(|s| is_left_recursive(rule_symbol, s)),
        Symbol::Choice(choices) => choices.iter().any(|s| is_left_recursive(rule_symbol, s)),
        Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
            is_left_recursive(rule_symbol, inner)
        }
        _ => false,
    }
}

fn is_right_recursive(rule_symbol: &SymbolId, symbol: &Symbol) -> bool {
    match symbol {
        Symbol::NonTerminal(name) => name == rule_symbol,
        Symbol::Sequence(seq) => seq
            .last()
            .is_some_and(|s| is_right_recursive(rule_symbol, s)),
        Symbol::Choice(choices) => choices.iter().any(|s| is_right_recursive(rule_symbol, s)),
        Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
            is_right_recursive(rule_symbol, inner)
        }
        _ => false,
    }
}

fn collect_terminals(symbol: &Symbol, terminals: &mut HashSet<String>) {
    match symbol {
        Symbol::Terminal(term_id) => {
            terminals.insert(term_id.0.to_string());
        }
        Symbol::Sequence(seq) | Symbol::Choice(seq) => {
            for s in seq {
                collect_terminals(s, terminals);
            }
        }
        Symbol::Optional(inner) | Symbol::Repeat(inner) | Symbol::RepeatOne(inner) => {
            collect_terminals(inner, terminals);
        }
        _ => {}
    }
}

/// Build the parse table and list every cell with more than one action.
fn detect_conflicts(grammar: &Grammar) -> Result<Vec<Conflict>> {
    let mut grammar = grammar.clone();
    let sets = FirstFollowSets::compute_normalized(&mut grammar)
        .context("could not compute FIRST and FOLLOW sets")?;
    let table = build_lr1_automaton(&grammar, &sets).context("could not build the parse table")?;

    let mut conflicts = Vec::new();
    for detail in count_conflicts(&table).conflict_details {
        let kind = match detail.conflict_type {
            ConflictType::ShiftReduce => ConflictKind::ShiftReduce,
            // `Mixed` is what is left over, such as accepting versus reducing.
            // Accepting completes the start rule, so it is a choice of reductions.
            ConflictType::ReduceReduce | ConflictType::Mixed => ConflictKind::ReduceReduce,
        };
        conflicts.push(Conflict {
            kind,
            state: usize::from(detail.state.0),
            symbol: detail.symbol_name.clone(),
            description: detail.to_string(),
        });
    }
    Ok(conflicts)
}

fn generate_suggestions(
    _grammar: &Grammar,
    stats: &GrammarStats,
    conflicts: &[Conflict],
) -> Vec<Suggestion> {
    let mut suggestions = Vec::new();

    // Check for high recursion
    if stats.left_recursive_rules > stats.rule_count / 4 {
        suggestions.push(Suggestion {
            level: SuggestionLevel::Warning,
            message: "High amount of left recursion detected. Consider using iterative rules."
                .to_string(),
            rule: None,
        });
    }

    // Check for missing terminals
    if stats.terminal_count == 0 {
        suggestions.push(Suggestion {
            level: SuggestionLevel::Error,
            message: "No terminal symbols found in grammar.".to_string(),
            rule: None,
        });
    }

    // Check for conflicts
    if !conflicts.is_empty() {
        suggestions.push(Suggestion {
            level: SuggestionLevel::Warning,
            message: format!(
                "{} conflicts detected. Consider adding precedence rules.",
                conflicts.len()
            ),
            rule: None,
        });
    }

    // Check for complexity
    if stats.max_rule_length > 10 {
        suggestions.push(Suggestion {
            level: SuggestionLevel::Info,
            message: "Some rules are very long. Consider breaking them into smaller rules."
                .to_string(),
            rule: None,
        });
    }

    // Check for potential performance issues
    if stats.rule_count > 1000 {
        suggestions.push(Suggestion {
            level: SuggestionLevel::Info,
            message: "Large grammar detected. Consider enabling optimizations.".to_string(),
            rule: None,
        });
    }

    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;
    use adze_ir::builder::GrammarBuilder;

    fn sums() -> GrammarBuilder {
        GrammarBuilder::new("sums")
            .token("number", "0")
            .token("plus", "+")
            .rule("sum", vec!["number"])
            .start("sum")
    }

    #[test]
    fn ambiguous_grammar_reports_its_conflict() {
        let grammar = sums().rule("sum", vec!["sum", "plus", "sum"]).build();
        let analysis = analyze_grammar(&grammar).unwrap();
        assert_eq!(analysis.conflicts.len(), 1, "{:?}", analysis.conflicts);
        let conflict = &analysis.conflicts[0];
        assert!(matches!(conflict.kind, ConflictKind::ShiftReduce));
        assert_eq!(conflict.symbol, "plus");
        assert!(
            analysis
                .suggestions
                .iter()
                .any(|suggestion| suggestion.message.contains("1 conflicts detected"))
        );
    }

    #[test]
    fn unambiguous_grammar_reports_no_conflict() {
        let grammar = sums().rule("sum", vec!["sum", "plus", "number"]).build();
        let analysis = analyze_grammar(&grammar).unwrap();
        assert!(analysis.conflicts.is_empty(), "{:?}", analysis.conflicts);
        assert!(
            !analysis
                .suggestions
                .iter()
                .any(|suggestion| suggestion.message.contains("not checked"))
        );
    }

    #[test]
    fn grammar_without_a_table_says_conflicts_were_not_checked() {
        let analysis = analyze_grammar(&Grammar::default()).unwrap();
        assert!(analysis.conflicts.is_empty());
        assert!(
            analysis
                .suggestions
                .iter()
                .any(|suggestion| suggestion.message.contains("Conflicts were not checked"))
        );
    }
}
