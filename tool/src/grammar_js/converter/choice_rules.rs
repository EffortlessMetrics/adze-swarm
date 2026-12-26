use super::{GrammarJsConverter, JsRule, RhsAndFields};
use adze_ir::{Associativity, Grammar, PrecedenceKind, Symbol, SymbolId};
use anyhow::Result;
use std::collections::{HashMap, HashSet};

impl GrammarJsConverter {
    fn field_wrapper(member: &JsRule) -> Option<(&str, &str)> {
        let (field, content) = Self::child_field(member)?;
        match Self::without_precedence(content) {
            JsRule::Symbol { name } => Some((field, name)),
            _ => None,
        }
    }

    /// Inlined named leaves normally reference their backing token. Two
    /// alternatives with the same label and spelling would then lose the
    /// only stable identity that distinguishes the selected transforms.
    /// Keep their declared wrapper as the field target in that case.
    fn colliding_leaf_wrappers<'a>(&self, members: &'a [JsRule]) -> HashSet<(&'a str, &'a str)> {
        let mut first = HashMap::new();
        let mut collisions = HashSet::new();
        for member in members {
            if let Some((name, wrapper)) = Self::field_wrapper(member)
                && self.grammar_js.has_explicit_wrapper_relation(wrapper)
                && let Some(token) = self.grammar_js.wrapper_token_relations.get(wrapper)
                && let Some(previous) = first.insert((name, token), wrapper)
                && previous != wrapper
            {
                collisions.extend([(name, previous), (name, wrapper)]);
            }
        }
        collisions
    }

    pub(super) fn convert_choice_rule(
        &mut self,
        grammar: &mut Grammar,
        lhs: SymbolId,
        members: &[JsRule],
    ) -> Result<()> {
        eprintln!(
            "Debug: Converting CHOICE for {} with {} members",
            lhs.0,
            members.len()
        );

        let collisions = self.colliding_leaf_wrappers(members);
        for (index, member) in members.iter().enumerate() {
            let (body, precedence, associativity) = match member {
                JsRule::Prec { value, content } => (
                    &**content,
                    Some(PrecedenceKind::Static(*value as i16)),
                    None,
                ),
                JsRule::PrecLeft { value, content } => (
                    &**content,
                    Some(PrecedenceKind::Static(*value as i16)),
                    Some(Associativity::Left),
                ),
                JsRule::PrecRight { value, content } => (
                    &**content,
                    Some(PrecedenceKind::Static(*value as i16)),
                    Some(Associativity::Right),
                ),
                _ => (member, None, None),
            };
            let (rhs, fields) =
                self.choice_member_rhs(grammar, body, &collisions)
                    .map_err(|error| {
                        error.context(format!("failed to convert CHOICE member {index}"))
                    })?;
            if !rhs.is_empty() {
                self.add_rule_with_fields(grammar, lhs, rhs, precedence, associativity, fields)?;
            }
        }
        Ok(())
    }

    fn choice_member_rhs(
        &mut self,
        grammar: &mut Grammar,
        member: &JsRule,
        collisions: &HashSet<(&str, &str)>,
    ) -> Result<RhsAndFields> {
        if let JsRule::Seq { members } = member {
            return self.seq_to_rhs_and_fields(grammar, members);
        }
        // Bind the same field seen by collision detection, even beneath
        // precedence annotations. Its explicit wrapper identifies the
        // selected alternative when literal and field metadata coincide.
        if let Some((name, wrapper)) = Self::field_wrapper(member)
            && collisions.contains(&(name, wrapper))
        {
            let symbol = self.symbol_names.get(wrapper).copied().ok_or_else(|| {
                anyhow::anyhow!("choice field '{name}' has no declared wrapper '{wrapper}'")
            })?;
            return Ok((
                vec![Symbol::NonTerminal(symbol)],
                vec![(self.get_or_create_field(name)?, 0)],
            ));
        }
        if let JsRule::Symbol { name } = Self::without_precedence(member)
            && self.grammar_js.has_explicit_wrapper_relation(name)
        {
            // A declared wrapper is semantic variant identity (ADR 0003).
            let symbol = self.symbol_names.get(name).copied().ok_or_else(|| {
                anyhow::anyhow!("explicit choice wrapper '{name}' has no declared rule")
            })?;
            return Ok((vec![Symbol::NonTerminal(symbol)], Vec::new()));
        }
        // A direct FIELD in CHOICE is an inlined declaration, including
        // names like V_1 that resemble sequence scaffolding.
        let (symbol, field) = self.child_symbol(grammar, member)?;
        Ok((vec![symbol], field.into_iter().map(|id| (id, 0)).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::grammar_js::{GrammarJs, Rule as JsRule};
    use adze_ir::{Associativity, PrecedenceKind, Symbol};

    /// Build a grammar from a single `source_file` rule body, driving the
    /// converter via its public entry point so we exercise the helpers under
    /// realistic state.
    fn convert_source(rule: JsRule) -> adze_ir::Grammar {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert("source_file".to_string(), rule);
        GrammarJsConverter::new(grammar_js).convert().unwrap()
    }

    fn source_file_id(grammar: &adze_ir::Grammar) -> adze_ir::SymbolId {
        grammar
            .rule_names
            .iter()
            .find_map(|(id, name)| (name == "source_file").then_some(*id))
            .expect("source_file should exist")
    }

    #[test]
    fn choice_with_two_symbol_members_emits_two_rules() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![
                    JsRule::Symbol {
                        name: "a".to_string(),
                    },
                    JsRule::Symbol {
                        name: "b".to_string(),
                    },
                ],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );
        grammar_js.rules.insert(
            "b".to_string(),
            JsRule::Pattern {
                value: r"[a-z]+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rules = grammar.rules.get(&source_file).expect("rules exist");
        assert_eq!(rules.len(), 2, "each choice member yields one rule");
        assert!(rules.iter().all(|r| r.rhs.len() == 1));
        assert!(rules.iter().all(|r| r.precedence.is_none()));
        assert!(rules.iter().all(|r| r.associativity.is_none()));
    }

    #[test]
    fn singleton_fields_survive_choice_and_precedence_lowering() {
        let field = |value: &str| JsRule::Field {
            name: "value".into(),
            content: Box::new(JsRule::String {
                value: value.into(),
            }),
        };
        let grammar = convert_source(JsRule::Choice {
            members: vec![
                field("A"),
                JsRule::PrecRight {
                    value: 3,
                    content: Box::new(field("B")),
                },
                JsRule::String { value: "-".into() },
            ],
        });
        let rules = &grammar.rules[&source_file_id(&grammar)];
        assert_eq!(rules.len(), 3);
        for (rule, expected) in rules.iter().zip(["A", "B", "-"]) {
            let [Symbol::Terminal(token)] = rule.rhs.as_slice() else {
                panic!("the choice member must stay a single token");
            };
            assert_eq!(
                grammar.tokens[token].pattern,
                adze_ir::TokenPattern::String(expected.into())
            );
        }
        let field_id = grammar
            .fields
            .iter()
            .find(|(_, name)| name.as_str() == "value")
            .map(|(id, _)| *id)
            .unwrap();
        assert_eq!(rules[0].fields, [(field_id, 0)]);
        assert_eq!(rules[1].fields, [(field_id, 0)]);
        assert_eq!(rules[1].precedence, Some(PrecedenceKind::Static(3)));
        assert_eq!(rules[1].associativity, Some(Associativity::Right));
        assert!(rules[2].fields.is_empty());
    }

    #[test]
    fn choice_with_empty_members_emits_no_rules() {
        let grammar = convert_source(JsRule::Choice { members: vec![] });
        let source_file = source_file_id(&grammar);
        // No choice members means no rules added for source_file.
        assert!(
            grammar
                .rules
                .get(&source_file)
                .is_none_or(|rules| rules.is_empty())
        );
    }

    #[test]
    fn choice_member_prec_attaches_static_precedence_without_assoc() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![JsRule::Prec {
                    value: 7,
                    content: Box::new(JsRule::Symbol {
                        name: "a".to_string(),
                    }),
                }],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        assert_eq!(rule.precedence, Some(PrecedenceKind::Static(7)));
        assert_eq!(rule.associativity, None);
    }

    #[test]
    fn choice_member_prec_left_attaches_left_associativity() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![JsRule::PrecLeft {
                    value: 3,
                    content: Box::new(JsRule::Symbol {
                        name: "a".to_string(),
                    }),
                }],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        assert_eq!(rule.precedence, Some(PrecedenceKind::Static(3)));
        assert_eq!(rule.associativity, Some(Associativity::Left));
    }

    #[test]
    fn choice_member_prec_right_attaches_right_associativity() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![JsRule::PrecRight {
                    value: 5,
                    content: Box::new(JsRule::Symbol {
                        name: "a".to_string(),
                    }),
                }],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        assert_eq!(rule.precedence, Some(PrecedenceKind::Static(5)));
        assert_eq!(rule.associativity, Some(Associativity::Right));
    }

    #[test]
    fn choice_member_prec_with_seq_inlines_sequence_into_rhs() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![JsRule::Prec {
                    value: 2,
                    content: Box::new(JsRule::Seq {
                        members: vec![
                            JsRule::Symbol {
                                name: "a".to_string(),
                            },
                            JsRule::Symbol {
                                name: "b".to_string(),
                            },
                        ],
                    }),
                }],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );
        grammar_js.rules.insert(
            "b".to_string(),
            JsRule::Pattern {
                value: r"[a-z]+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        // The Seq members are inlined into the rhs (length 2), not wrapped.
        assert_eq!(rule.rhs.len(), 2);
        assert_eq!(rule.precedence, Some(PrecedenceKind::Static(2)));
    }

    #[test]
    fn choice_member_prec_with_empty_seq_emits_no_rule() {
        // Empty Seq -> rhs empty -> falls through; rule_to_symbol on Seq returns None.
        let grammar = convert_source(JsRule::Choice {
            members: vec![JsRule::Prec {
                value: 1,
                content: Box::new(JsRule::Seq { members: vec![] }),
            }],
        });
        let source_file = source_file_id(&grammar);
        assert!(
            grammar
                .rules
                .get(&source_file)
                .is_none_or(|rules| rules.is_empty())
        );
    }

    #[test]
    fn choice_member_seq_with_members_emits_rule() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Choice {
                members: vec![JsRule::Seq {
                    members: vec![
                        JsRule::Symbol {
                            name: "a".to_string(),
                        },
                        JsRule::Symbol {
                            name: "b".to_string(),
                        },
                    ],
                }],
            },
        );
        grammar_js.rules.insert(
            "a".to_string(),
            JsRule::Pattern {
                value: r"\d+".to_string(),
            },
        );
        grammar_js.rules.insert(
            "b".to_string(),
            JsRule::Pattern {
                value: r"[a-z]+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        assert_eq!(rule.rhs.len(), 2);
        assert!(rule.precedence.is_none());
        assert!(rule.associativity.is_none());
    }

    #[test]
    fn choice_member_empty_seq_emits_no_rule() {
        let grammar = convert_source(JsRule::Choice {
            members: vec![JsRule::Seq { members: vec![] }],
        });
        let source_file = source_file_id(&grammar);
        assert!(
            grammar
                .rules
                .get(&source_file)
                .is_none_or(|rules| rules.is_empty())
        );
    }

    #[test]
    fn choice_fallthrough_with_string_member_emits_terminal_rule() {
        // String falls through to the `_` arm, which calls rule_to_symbol.
        let grammar = convert_source(JsRule::Choice {
            members: vec![JsRule::String {
                value: "x".to_string(),
            }],
        });
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        assert_eq!(rule.rhs.len(), 1);
        assert!(matches!(rule.rhs[0], Symbol::Terminal(_)));
    }

    #[test]
    fn choice_fallthrough_with_unresolvable_blank_emits_epsilon_rule() {
        // After #829, rule_to_symbol handles Choice([Blank]) by creating
        // an auxiliary non-terminal with an Epsilon production.
        let grammar = convert_source(JsRule::Choice {
            members: vec![JsRule::Blank],
        });
        // The Choice handler creates a _choice_aux_N non-terminal with
        // an Epsilon production. Verify at least one Epsilon rule exists.
        assert!(
            grammar.rules.values().any(|rules| {
                rules
                    .iter()
                    .any(|r| r.rhs.len() == 1 && matches!(r.rhs[0], adze_ir::Symbol::Epsilon))
            }),
            "Choice([Blank]) should produce an Epsilon rule"
        );
    }
}
