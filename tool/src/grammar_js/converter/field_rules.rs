use super::{GrammarJsConverter, JsRule};
use adze_ir::{FieldId, Grammar, Symbol, SymbolId};
use anyhow::Result;

impl GrammarJsConverter {
    pub(super) fn convert_field_rule(
        &mut self,
        grammar: &mut Grammar,
        lhs: SymbolId,
        name: &str,
        content: &JsRule,
    ) -> Result<()> {
        let field_id = self.field_for_child(name, content)?;
        // collect_symbols reserves every rule up front. convert_rules visits
        // each declaration once and rule_to_symbol handles forward token
        // references. Re-entering the referenced body here allocates fresh
        // repeat/choice helpers and can recurse indefinitely on cyclic fields.

        eprintln!(
            "Debug: FIELD conversion - lhs: SymbolId({}), field: {}, content: {:?}",
            lhs.0, name, content
        );

        if let JsRule::Choice { members } = content {
            self.convert_field_choice(grammar, lhs, field_id, members)?;
        } else {
            let symbol = self.rule_to_symbol(grammar, content)?;
            self.add_rule_with_fields(grammar, lhs, vec![symbol], None, None, vec![(field_id, 0)])?;
        }
        Ok(())
    }

    fn convert_field_choice(
        &mut self,
        grammar: &mut Grammar,
        lhs: SymbolId,
        field_id: FieldId,
        members: &[JsRule],
    ) -> Result<()> {
        let retained =
            self.choice_wrapper_slots(members, super::choice_rules::ChoiceSite::Field)?;
        for (index, member) in members.iter().enumerate() {
            if matches!(member, JsRule::Blank) {
                self.add_rule(grammar, lhs, vec![], None, None)?;
            } else {
                let symbol = if let Some(slots) = retained.get(&index) {
                    if matches!(Self::without_precedence(member), JsRule::Seq { .. }) {
                        let helper = self.aux_symbol(grammar, "seq")?;
                        let (rhs, fields) = self.choice_member_rhs(grammar, member, Some(slots))?;
                        self.add_rule_with_fields(grammar, helper, rhs, None, None, fields)?;
                        Symbol::NonTerminal(helper)
                    } else {
                        let id = slots.get(&0).ok_or_else(|| {
                            anyhow::anyhow!("missing choice wrapper at field position zero")
                        })?;
                        Symbol::NonTerminal(*id)
                    }
                } else {
                    self.rule_to_symbol(grammar, member)?
                };
                self.add_rule_with_fields(
                    grammar,
                    lhs,
                    vec![symbol],
                    None,
                    None,
                    vec![(field_id, 0)],
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::grammar_js::{GrammarJs, Rule as JsRule};
    use adze_ir::Symbol;

    fn source_file_id(grammar: &adze_ir::Grammar) -> adze_ir::SymbolId {
        grammar
            .rule_names
            .iter()
            .find_map(|(id, name)| (name == "source_file").then_some(*id))
            .expect("source_file should exist")
    }

    #[test]
    fn field_with_symbol_content_records_field_at_position_zero() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        // Wrap the field in a Seq so the rule_body dispatch routes to the
        // sequence path; the field on its own at the top level still exercises
        // convert_field_rule via convert_rule_body's Field arm.
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Field {
                name: "head".to_string(),
                content: Box::new(JsRule::Symbol {
                    name: "ident".to_string(),
                }),
            },
        );
        grammar_js.rules.insert(
            "ident".to_string(),
            JsRule::Pattern {
                value: r"[a-z]+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rule = &grammar.rules[&source_file][0];
        assert_eq!(rule.rhs.len(), 1);
        let head_field = grammar
            .fields
            .iter()
            .find_map(|(id, name)| (name == "head").then_some(*id))
            .expect("head field should be registered");
        assert_eq!(rule.fields, vec![(head_field, 0)]);
    }

    #[test]
    fn field_with_unresolvable_blank_emits_no_rule_but_registers_field() {
        // Blank standalone returns None from rule_to_symbol, so no rule is added.
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Field {
                name: "absent".to_string(),
                content: Box::new(JsRule::Blank),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        // After #829, rule_to_symbol handles Blank inside FIELD content by
        // returning Symbol::Epsilon. The field content resolves to Epsilon,
        // which means the parent rule's RHS includes the field's Epsilon symbol.
        // The field is still created via get_or_create_field before resolution.
        assert!(
            grammar.fields.iter().any(|(_, name)| name == "absent"),
            "field id should still be allocated"
        );
    }

    #[test]
    fn field_with_choice_blank_member_emits_empty_rule() {
        // Choice containing JsRule::Blank triggers the BLANK branch in
        // convert_field_choice: add an empty rule (no field metadata).
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Field {
                name: "tail".to_string(),
                content: Box::new(JsRule::Choice {
                    members: vec![JsRule::Blank],
                }),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rules = grammar.rules.get(&source_file).expect("rules exist");
        assert_eq!(rules.len(), 1);
        assert!(
            rules[0].rhs.is_empty(),
            "BLANK choice member adds an empty production"
        );
        assert!(
            rules[0].fields.is_empty(),
            "BLANK production carries no field metadata"
        );
    }

    #[test]
    fn field_with_choice_symbol_member_attaches_field_per_alternative() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Field {
                name: "any".to_string(),
                content: Box::new(JsRule::Choice {
                    members: vec![
                        JsRule::Symbol {
                            name: "a".to_string(),
                        },
                        JsRule::Symbol {
                            name: "b".to_string(),
                        },
                    ],
                }),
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
        assert_eq!(rules.len(), 2, "one rule per choice alternative");
        let any_field = grammar
            .fields
            .iter()
            .find_map(|(id, name)| (name == "any").then_some(*id))
            .expect("any field should be registered");
        for rule in rules {
            assert_eq!(rule.rhs.len(), 1);
            assert_eq!(rule.fields, vec![(any_field, 0)]);
        }
    }

    #[test]
    fn field_with_choice_mixed_blank_and_symbol_yields_optional_shape() {
        // The classic optional pattern: a field that can be present or empty.
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Field {
                name: "maybe".to_string(),
                content: Box::new(JsRule::Choice {
                    members: vec![
                        JsRule::Blank,
                        JsRule::Symbol {
                            name: "ident".to_string(),
                        },
                    ],
                }),
            },
        );
        grammar_js.rules.insert(
            "ident".to_string(),
            JsRule::Pattern {
                value: r"[a-z]+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let source_file = source_file_id(&grammar);
        let rules = grammar.rules.get(&source_file).expect("rules exist");
        assert_eq!(rules.len(), 2);
        let maybe_field = grammar
            .fields
            .iter()
            .find_map(|(id, name)| (name == "maybe").then_some(*id))
            .expect("maybe field should be registered");

        let empty_rule = rules
            .iter()
            .find(|r| r.rhs.is_empty())
            .expect("empty BLANK rule should exist");
        assert!(empty_rule.fields.is_empty());

        let symbol_rule = rules
            .iter()
            .find(|r| !r.rhs.is_empty())
            .expect("non-empty rule should exist");
        assert_eq!(symbol_rule.fields, vec![(maybe_field, 0)]);
    }

    #[test]
    fn field_dedups_field_id_when_name_reused() {
        // Two top-level Field rules with the same field name must share one
        // FieldId (exercises the get_or_create_field hit path inside the
        // helper across multiple call sites).
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Field {
                name: "shared".to_string(),
                content: Box::new(JsRule::Symbol {
                    name: "a".to_string(),
                }),
            },
        );
        grammar_js.rules.insert(
            "second".to_string(),
            JsRule::Field {
                name: "shared".to_string(),
                content: Box::new(JsRule::Symbol {
                    name: "b".to_string(),
                }),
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
        let shared_count = grammar
            .fields
            .iter()
            .filter(|(_, name)| *name == "shared")
            .count();
        assert_eq!(shared_count, 1, "duplicate field names must dedupe");
    }

    fn recursive_field_source() -> JsRule {
        JsRule::Field {
            name: "items".into(),
            content: Box::new(JsRule::Symbol {
                name: "list".into(),
            }),
        }
    }

    fn assert_single_recursive_list(reverse: bool) {
        // source_file -> list[items], list -> "[" source_file* "]".
        // A second conversion of list would allocate a fresh repeat helper,
        // making two competing alternatives for every nonempty list.
        let mut source = GrammarJs::new("recursive_list".into());
        let list = JsRule::Seq {
            members: vec![
                JsRule::String { value: "[".into() },
                JsRule::Repeat {
                    content: Box::new(JsRule::Symbol {
                        name: "source_file".into(),
                    }),
                },
                JsRule::String { value: "]".into() },
            ],
        };
        source
            .rules
            .insert("source_file".into(), recursive_field_source());
        source.rules.insert("list".into(), list);
        if reverse {
            source.rules.reverse();
        }
        let grammar = GrammarJsConverter::new(source).convert().unwrap();
        let [owner] = grammar.rules[&source_file_id(&grammar)].as_slice() else {
            panic!("one owner");
        };
        assert_eq!(owner.fields.len(), 1);
        assert_eq!(owner.fields[0].1, 0);
        assert_eq!(grammar.fields[&owner.fields[0].0], "items");
        let [Symbol::NonTerminal(list)] = owner.rhs.as_slice() else {
            panic!("the declared list stays a named nonterminal");
        };
        assert_eq!(grammar.rule_names[list], "list");
        let rules = &grammar.rules[list];
        assert_eq!(
            rules.len(),
            1,
            "one source declaration, one list alternative"
        );
        let [
            Symbol::Terminal(_),
            Symbol::NonTerminal(tail),
            Symbol::Terminal(_),
        ] = rules[0].rhs.as_slice()
        else {
            panic!("the only helper is the recursive repetition");
        };
        let repeat = &grammar.rules[tail];
        assert_eq!(repeat.len(), 2);
        assert!(repeat[0].rhs.is_empty());
        assert_eq!(
            repeat[1].rhs,
            [Symbol::NonTerminal(*tail), Symbol::NonTerminal(owner.lhs)]
        );
        assert_eq!(grammar.rules.len(), 3);
    }

    #[test]
    fn field_forward_reference_lowers_recursive_list_once() {
        assert_single_recursive_list(false);
    }

    #[test]
    fn field_reverse_reference_lowers_recursive_list_once() {
        assert_single_recursive_list(true);
    }

    #[test]
    fn recursive_optional_variant_field_resolves_to_the_declared_owner() {
        // Lowering the FIELD inside this optional must reference Expr
        // without recursively lowering Expr again in the build script.
        let module = syn::parse_quote! {
            #[adze::grammar("recursive_field")]
            mod grammar {
                #[adze::language]
                pub enum Expr {
                    Number(#[adze::leaf(pattern = r"\d+", try_transform = |s| s.parse::<u8>())] u8),
                    Tag(#[adze::leaf(text = "@")] (), Option<Box<Expr>>),
                }
            }
        };
        let source = crate::expansion::generate_grammar(&module).unwrap();
        let js = crate::grammar_js::from_json(&source).unwrap();
        let grammar = GrammarJsConverter::new(js).convert().unwrap();
        let owner = grammar.find_symbol_by_name("Expr").unwrap();
        let [_, tag] = grammar.rules[&owner].as_slice() else {
            panic!("each enum alternative lowers once");
        };
        let [Symbol::Terminal(_), Symbol::NonTerminal(optional)] = tag.rhs.as_slice() else {
            panic!("tag followed by the optional recursive expression");
        };
        assert_eq!(
            grammar.optional_origins[optional].present,
            Symbol::NonTerminal(owner)
        );
        assert_eq!(grammar.rules[optional].len(), 2);
    }

    #[test]
    fn field_missing_reference_remains_an_error() {
        let mut source = GrammarJs::new("missing_list".into());
        source
            .rules
            .insert("source_file".into(), recursive_field_source());
        let err = GrammarJsConverter::new(source).convert().unwrap_err();
        assert_eq!(
            err.root_cause().to_string(),
            "Symbol 'list' referenced in 'source_file' not found"
        );
    }

    #[test]
    fn a_forward_field_reference_keeps_the_wrapped_token_and_its_lexical_metadata() {
        for pattern in [false, true] {
            for immediate in [false, true] {
                for forward in [false, true] {
                    let mut js = GrammarJs::new("ordered".into());
                    js.start_symbol = Some("source_file".into());
                    let content = Box::new(if pattern {
                        JsRule::Pattern {
                            value: "[a-z]+".into(),
                        }
                    } else {
                        JsRule::String {
                            value: "abc".into(),
                        }
                    });
                    let word = if immediate {
                        JsRule::ImmediateToken { content }
                    } else {
                        JsRule::Token { content }
                    };
                    let field = JsRule::Field {
                        name: "word".into(),
                        content: Box::new(JsRule::Symbol {
                            name: "ident".into(),
                        }),
                    };
                    let mut rules = [("source_file", field), ("ident", word)];
                    if !forward {
                        rules.reverse();
                    }
                    js.rules
                        .extend(rules.map(|(name, body)| (name.into(), body)));
                    let grammar = GrammarJsConverter::new(js).convert().unwrap();
                    let ident = grammar.find_symbol_by_name("ident").unwrap();
                    let target = &grammar.rules[&source_file_id(&grammar)][0];
                    assert_eq!(grammar.rules[&ident].len(), 1);
                    assert_eq!(
                        target.rhs, grammar.rules[&ident][0].rhs,
                        "pattern={pattern}, immediate={immediate}, forward={forward}"
                    );
                    let [Symbol::Terminal(token)] = target.rhs.as_slice() else {
                        panic!("expected the backing token");
                    };
                    assert_eq!(target.fields.len(), 1);
                    assert_eq!(grammar.fields[&target.fields[0].0], "word");
                    let metadata = grammar.lexical_metadata_for(*token);
                    assert_eq!(metadata.immediate, immediate);
                    if !immediate {
                        // A text wins a tie with a pattern in `token(...)`.
                        let priority = adze_ir::TOKEN_WRAPPER_PRIORITY + 2 * i16::from(!pattern);
                        assert_eq!(metadata.lexical_priority, priority);
                    }
                }
            }
        }
    }

    #[test]
    fn field_with_nested_symbol_keeps_dependency_and_its_token() {
        let mut grammar_js = GrammarJs::new("test".to_string());
        grammar_js.rules.insert(
            "source_file".to_string(),
            JsRule::Field {
                name: "inner".to_string(),
                content: Box::new(JsRule::Symbol {
                    name: "ident".to_string(),
                }),
            },
        );
        grammar_js.rules.insert(
            "ident".to_string(),
            JsRule::Pattern {
                value: r"[a-z]+".to_string(),
            },
        );

        let grammar = GrammarJsConverter::new(grammar_js).convert().unwrap();
        let ident = grammar
            .rule_names
            .iter()
            .find_map(|(id, name)| (name == "ident").then_some(*id))
            .expect("ident symbol exists");
        let ident_rules = grammar.rules.get(&ident).expect("ident has rules");
        assert_eq!(ident_rules.len(), 1);
        assert_eq!(
            grammar.rules[&source_file_id(&grammar)][0].rhs,
            ident_rules[0].rhs
        );
        assert!(matches!(
            ident_rules[0].rhs.as_slice(),
            [Symbol::Terminal(_)]
        ));
    }
}
