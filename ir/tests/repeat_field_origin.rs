//! Independent explicit-IR producer oracles. No selected-node or ABI claim.
use adze_ir::{FieldId, Grammar, ProductionId, Rule, RuleId, SourceRuleId, Symbol, SymbolId};

fn term(n: u16) -> Symbol {
    Symbol::Terminal(SymbolId(n))
}
fn named(n: u16) -> Symbol {
    Symbol::NonTerminal(SymbolId(n))
}
fn repeat(item: Symbol) -> Symbol {
    Symbol::Repeat(Box::new(item))
}
fn add(g: &mut Grammar, lhs: u16, rhs: Vec<Symbol>, fields: Vec<(FieldId, usize)>, p: u16) {
    g.add_rule(Rule {
        lhs: SymbolId(lhs),
        rhs,
        fields,
        production_id: ProductionId(p),
        associativity: None,
        precedence: None,
    });
}
fn fixture() -> Grammar {
    let mut g = Grammar::new("bracketed-items".into());
    g.fields.insert(FieldId(1), "items".into());
    g.rule_names.insert(SymbolId(11), "item".into());
    add(
        &mut g,
        10,
        vec![term(2), repeat(named(11)), term(3)],
        vec![(FieldId(1), 1)],
        0,
    );
    add(&mut g, 11, vec![term(1)], vec![], 1);
    g
}
#[test]
fn test_records_actual_bracketed_item_producer_without_changing_native_or_wire_data() {
    let mut g = fixture();
    let mut legacy = g.clone();
    legacy.try_normalize().unwrap();
    let origins = g.try_normalize_with_repeat_field_origins().unwrap();
    assert_eq!(g, legacy);
    assert_eq!(
        postcard::to_stdvec(&g).unwrap(),
        postcard::to_stdvec(&legacy).unwrap()
    );
    let [site] = origins.as_slice() else {
        panic!("one source field site")
    };
    assert_eq!(
        site.source_rule(),
        SourceRuleId {
            owner: SymbolId(10),
            alternative: 0
        }
    );
    assert_eq!(
        (
            site.field(),
            site.source_rhs_position(),
            site.lowered_rhs_position()
        ),
        (FieldId(1), 1, 1)
    );
    assert_eq!(site.helper(), SymbolId(1011));
    assert_eq!(site.item(), &named(11)); // The target is the item, not its letter (token 1).
    // Source rules keep their dense RuleIds; helper rules follow them (#979).
    assert_eq!(g.production_id_for_rule(RuleId(0)), Some(ProductionId(0)));
    assert_eq!(g.production_id_for_rule(RuleId(1)), Some(ProductionId(1)));
    assert_eq!(g.production_id_for_rule(RuleId(2)), Some(ProductionId(2)));
    assert_eq!(g.production_id_for_rule(RuleId(3)), Some(ProductionId(3)));
    let helper_rules = &g.rules[&site.helper()];
    assert_eq!(
        helper_rules[site.recursive_alternative()].rhs,
        [named(1011), named(11)]
    );
    assert_eq!(
        helper_rules[site.empty_alternative()].rhs,
        [Symbol::Epsilon]
    );
    assert!(
        g.try_normalize_with_repeat_field_origins()
            .unwrap()
            .is_empty()
    );
}
#[test]
fn test_distinct_alternatives_and_sites_survive_shared_productions_and_sequence_expansion() {
    let mut g = Grammar::new("distinct".into());
    g.fields.insert(FieldId(1), "xs".into());
    for atom in [term(3), Symbol::External(SymbolId(3))] {
        add(
            &mut g,
            10,
            vec![
                Symbol::Sequence(vec![term(1), Symbol::Sequence(vec![term(2), term(2)])]),
                repeat(atom.clone()),
                repeat(atom),
            ],
            vec![(FieldId(1), 1), (FieldId(1), 2)],
            7,
        );
    }
    let sites = g.try_normalize_with_repeat_field_origins().unwrap();
    assert_eq!(sites.len(), 4);
    let mut helpers = std::collections::BTreeSet::new();
    for (i, site) in sites.iter().enumerate() {
        assert_eq!(site.source_rule().alternative, i / 2);
        assert_eq!(site.source_rhs_position(), 1 + i % 2);
        assert_eq!(site.lowered_rhs_position(), 3 + i % 2);
        assert_eq!(
            site.item(),
            &if i < 2 {
                term(3)
            } else {
                Symbol::External(SymbolId(3))
            }
        );
        assert!(helpers.insert(site.helper()));
        let alternative = &g.rules[&SymbolId(10)][i / 2];
        assert_eq!(alternative.production_id, ProductionId(7));
        assert_eq!(
            alternative.rhs[3 + i % 2],
            Symbol::NonTerminal(site.helper())
        );
    }
}
#[test]
fn test_matching_normalized_shapes_and_ids_cannot_create_a_producer_record() {
    let mut original = fixture();
    let sites = original.try_normalize_with_repeat_field_origins().unwrap();
    let site = &sites[0];
    let mut foreign = Grammar::new("unrelated".into());
    foreign.fields.insert(site.field(), "other-field".into());
    add(
        &mut foreign,
        10,
        vec![term(2), named(1011), term(3)],
        vec![(FieldId(1), 1)],
        10,
    );
    add(&mut foreign, 1011, vec![named(1011), named(11)], vec![], 20);
    add(&mut foreign, 1011, vec![Symbol::Epsilon], vec![], 30);
    add(&mut foreign, 11, vec![term(1)], vec![], 40);
    assert_eq!(
        foreign.rules[&site.source_rule().owner][0].rhs[site.lowered_rhs_position()],
        Symbol::NonTerminal(site.helper())
    );
    assert!(
        foreign
            .try_normalize_with_repeat_field_origins()
            .unwrap()
            .is_empty()
    );
}
#[test]
fn test_no_invented_origins_for_unfielded_or_non_source_helpers() {
    let mut g = Grammar::new("unsupported".into());
    g.fields.insert(FieldId(1), "xs".into());
    add(
        &mut g,
        10,
        vec![
            repeat(term(1)),
            repeat(Symbol::Sequence(vec![term(1), term(2)])),
            Symbol::RepeatOne(Box::new(term(2))),
            Symbol::Sequence(vec![repeat(term(2))]),
        ],
        vec![(FieldId(1), 1), (FieldId(1), 2), (FieldId(1), 3)],
        0,
    );
    // Directly fielded composite and RepeatOne sites record; the unfielded
    // repeat at 0 and the repeat nested inside a sequence at 3 do not.
    let sites = g.try_normalize_with_repeat_field_origins().unwrap();
    assert_eq!(sites.len(), 2);
    assert_eq!(sites[0].source_rhs_position(), 1);
    assert!(sites[0].is_nested_composite());
    assert_eq!(sites[0].kind(), adze_ir::RepeatKind::ZeroOrMore);
    assert_eq!(sites[0].min_occurrences(), 0);
    assert_eq!(sites[1].source_rhs_position(), 2);
    assert_eq!(sites[1].kind(), adze_ir::RepeatKind::OneOrMore);
    assert_eq!(sites[1].min_occurrences(), 1);
    assert_eq!(
        sites[1].base_alternative(),
        sites[1].recursive_alternative() + 1
    );
}

#[test]
fn test_repeatone_atom_records_one_or_more_site_with_base_not_empty() {
    let mut g = Grammar::new("repeat-one".into());
    g.fields.insert(FieldId(1), "items".into());
    add(
        &mut g,
        10,
        vec![term(2), Symbol::RepeatOne(Box::new(named(11))), term(3)],
        vec![(FieldId(1), 1)],
        0,
    );
    add(&mut g, 11, vec![term(1)], vec![], 1);
    let sites = g.try_normalize_with_repeat_field_origins().unwrap();
    let [site] = sites.as_slice() else {
        panic!("one RepeatOne source site, got {sites:?}")
    };
    assert_eq!(site.item(), &named(11));
    assert_eq!(site.field(), FieldId(1));
    assert_eq!(site.kind(), adze_ir::RepeatKind::OneOrMore);
    assert_eq!(site.min_occurrences(), 1);
    assert!(!site.is_nested_composite());
    let helper_rules = &g.rules[&site.helper()];
    assert_eq!(
        helper_rules[site.recursive_alternative()].rhs,
        [named(site.helper().0), named(11)]
    );
    assert_eq!(helper_rules[site.base_alternative()].rhs, [named(11)]);
    assert!(
        helper_rules
            .iter()
            .all(|r| r.rhs != [Symbol::Epsilon] && !r.rhs.is_empty()),
        "RepeatOne must not emit a zero-occurrence alternative"
    );
    // Retained record carries the same kind.
    assert_eq!(g.repeat_field_origins.len(), 1);
    assert_eq!(g.repeat_field_origins[0].kind(), site.kind());
}

#[test]
fn test_repeatone_composite_sequence_records_site() {
    let item = Symbol::Sequence(vec![term(1), term(2)]);
    let mut g = Grammar::new("repeat-one-composite".into());
    g.fields.insert(FieldId(1), "xs".into());
    add(
        &mut g,
        10,
        vec![Symbol::RepeatOne(Box::new(item.clone()))],
        vec![(FieldId(1), 0)],
        0,
    );
    let sites = g.try_normalize_with_repeat_field_origins().unwrap();
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0].item(), &item);
    assert!(sites[0].is_nested_composite());
    assert_eq!(sites[0].min_occurrences(), 1);
}

#[test]
fn test_no_origin_for_degenerate_empty_items() {
    let mut g = Grammar::new("degenerate".into());
    g.fields.insert(FieldId(1), "xs".into());
    add(
        &mut g,
        10,
        vec![
            repeat(Symbol::Epsilon),
            repeat(Symbol::Sequence(vec![])),
            Symbol::RepeatOne(Box::new(Symbol::Sequence(vec![]))),
        ],
        vec![(FieldId(1), 0), (FieldId(1), 1), (FieldId(1), 2)],
        0,
    );
    assert!(
        g.try_normalize_with_repeat_field_origins()
            .unwrap()
            .is_empty(),
        "items expanding to no child cannot designate an occurrence"
    );
}

#[test]
fn test_no_origin_for_epsilon_only_composite_items() {
    for item in [
        Symbol::Sequence(vec![Symbol::Epsilon]),
        Symbol::Sequence(vec![Symbol::Sequence(vec![Symbol::Epsilon])]),
        Symbol::Choice(vec![Symbol::Epsilon]),
        Symbol::Optional(Box::new(Symbol::Epsilon)),
    ] {
        for wrap_repeatone in [false, true] {
            let mut g = Grammar::new("epsilon-composite".into());
            g.fields.insert(FieldId(1), "xs".into());
            let wrapped = if wrap_repeatone {
                Symbol::RepeatOne(Box::new(item.clone()))
            } else {
                repeat(item.clone())
            };
            add(&mut g, 10, vec![wrapped], vec![(FieldId(1), 0)], 0);
            assert!(
                g.try_normalize_with_repeat_field_origins()
                    .unwrap()
                    .is_empty(),
                "epsilon-only item {item:?} cannot designate an occurrence"
            );
        }
    }
}

#[test]
fn test_no_origin_escapes_a_refused_empty_choice_item() {
    // An empty choice is not an epsilon-only item: it has no alternative at
    // all, so its helper would have no rule and the repeat helper would
    // reference an undefined symbol. Normalization refuses it (#979), and a
    // refused normalization records nothing.
    for wrap_repeatone in [false, true] {
        let mut g = Grammar::new("empty-choice-item".into());
        g.fields.insert(FieldId(1), "xs".into());
        let item = Symbol::Choice(vec![]);
        let wrapped = if wrap_repeatone {
            Symbol::RepeatOne(Box::new(item))
        } else {
            repeat(item)
        };
        add(&mut g, 10, vec![wrapped], vec![(FieldId(1), 0)], 0);
        let before = g.clone();
        assert!(matches!(
            g.try_normalize_with_repeat_field_origins(),
            Err(adze_ir::GrammarError::EmptyChoice { lhs }) if lhs == SymbolId(10)
        ));
        assert_eq!(g, before);
    }
}

#[test]
fn test_nested_composite_items_inside_repeat_are_producer_recorded() {
    // Choice / Optional / Repeat / RepeatOne inside Repeat: the item is
    // composite, but the site is still a direct fielded Repeat site and
    // must be recorded opaquely (rev4 projection admission is separate).
    for item in [
        Symbol::Choice(vec![term(1), named(11)]),
        Symbol::Optional(Box::new(term(1))),
        Symbol::Repeat(Box::new(term(1))),
        Symbol::RepeatOne(Box::new(term(1))),
    ] {
        let mut g = Grammar::new("nested-composite".into());
        g.fields.insert(FieldId(1), "xs".into());
        add(
            &mut g,
            10,
            vec![repeat(item.clone())],
            vec![(FieldId(1), 0)],
            0,
        );
        add(&mut g, 11, vec![term(9)], vec![], 1);
        let sites = g.try_normalize_with_repeat_field_origins().unwrap();
        let [site] = sites.as_slice() else {
            panic!("one nested-composite site for {item:?}, got {sites:?}")
        };
        assert_eq!(site.item(), &item, "item preserved opaquely for {item:?}");
        assert!(
            site.is_nested_composite(),
            "composite item classified: {item:?}"
        );
        assert_eq!(
            g.rules[&site.helper()][site.empty_alternative()].rhs,
            [Symbol::Epsilon]
        );
    }
    // An epsilon-only composite item cannot designate an occurrence.
    let mut g = Grammar::new("nested-epsilon".into());
    g.fields.insert(FieldId(1), "xs".into());
    add(
        &mut g,
        10,
        vec![repeat(Symbol::Choice(vec![Symbol::Epsilon]))],
        vec![(FieldId(1), 0)],
        0,
    );
    assert!(
        g.try_normalize_with_repeat_field_origins()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn test_repeat_origins_are_retained_on_grammar_and_survive_round_trip() {
    let mut plain = fixture();
    plain.try_normalize().unwrap();
    assert_eq!(plain.repeat_field_origins.len(), 1);
    let site = &plain.repeat_field_origins[0];
    assert_eq!(site.helper(), SymbolId(1011));
    assert_eq!(site.item(), &named(11));
    // A second normalization records no new sites but must not erase the
    // retained producer record (unlike the out-of-band return above).
    assert!(
        plain
            .try_normalize_with_repeat_field_origins()
            .unwrap()
            .is_empty()
    );
    assert_eq!(plain.repeat_field_origins.len(), 1);
    let serialized = serde_json::to_string(&plain).unwrap();
    let roundtrip: Grammar = serde_json::from_str(&serialized).unwrap();
    assert_eq!(roundtrip.repeat_field_origins, plain.repeat_field_origins);
    assert_eq!(
        roundtrip.repeat_field_origins[0].kind(),
        adze_ir::RepeatKind::ZeroOrMore
    );
    // Legacy serialized origins without `kind` default to ZeroOrMore.
    let mut legacy_value = serde_json::to_value(&plain).unwrap();
    legacy_value["repeat_field_origins"][0]
        .as_object_mut()
        .unwrap()
        .remove("kind");
    let legacy: Grammar = serde_json::from_value(legacy_value).unwrap();
    assert_eq!(
        legacy.repeat_field_origins[0].kind(),
        adze_ir::RepeatKind::ZeroOrMore
    );
    // Legacy serialized origins without `entry_helper` report the single
    // allocated helper as both entry and loop helper.
    let mut legacy_value = serde_json::to_value(&plain).unwrap();
    legacy_value["repeat_field_origins"][0]
        .as_object_mut()
        .unwrap()
        .remove("entry_helper");
    let legacy: Grammar = serde_json::from_value(legacy_value).unwrap();
    assert_eq!(
        legacy.repeat_field_origins[0].entry_helper(),
        legacy.repeat_field_origins[0].helper()
    );
    // Map-based legacy input without the slot retains rules and no origins.
    let mut legacy = serde_json::to_value(&plain).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("repeat_field_origins");
    let legacy: Grammar = serde_json::from_value(legacy).unwrap();
    assert_eq!(legacy.rules, plain.rules);
    assert!(legacy.repeat_field_origins.is_empty());
}

#[test]
fn test_retained_origins_survive_later_normalization_with_new_repeat_site() {
    let mut g = fixture();
    g.try_normalize().unwrap();
    assert_eq!(g.repeat_field_origins.len(), 1);
    let first_helper = g.repeat_field_origins[0].helper();
    // Add a second fielded repeat owner after the first normalization and
    // normalize again: the previously retained record must not be replaced
    // by only the newly recorded site.
    g.fields.insert(FieldId(2), "more".into());
    add(
        &mut g,
        20,
        vec![repeat(named(11))],
        vec![(FieldId(2), 0)],
        5,
    );
    let new_sites = g.try_normalize_with_repeat_field_origins().unwrap();
    assert_eq!(new_sites.len(), 1);
    assert_eq!(
        g.repeat_field_origins.len(),
        2,
        "retained origins must accumulate, not be overwritten: {:?}",
        g.repeat_field_origins
    );
    assert!(
        g.repeat_field_origins
            .iter()
            .any(|site| site.helper() == first_helper && site.field() == FieldId(1))
    );
    assert!(
        g.repeat_field_origins
            .iter()
            .any(|site| site.field() == FieldId(2))
    );
}

#[test]
fn test_failed_normalization_leaks_neither_mutated_rules_nor_partial_origins() {
    use adze_ir::{AliasSequence, GrammarError};
    let mut g = fixture();
    // The first RHS slot allocates its repeat carrier before a later slot's
    // multi-child sequence refuses the alias. This exercises rollback, not
    // just a preflight error.
    let rule = &mut g.rules.get_mut(&SymbolId(10)).unwrap()[0];
    rule.rhs = vec![repeat(named(11)), Symbol::Sequence(vec![term(2), term(3)])];
    rule.fields = vec![(FieldId(1), 0)];
    g.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![None, Some("wide".to_owned())],
        },
    );
    let before = g.clone();
    assert!(matches!(
        g.try_normalize_with_repeat_field_origins(),
        Err(GrammarError::AliasOnExpandedSequence { .. })
    ));
    assert_eq!(g, before);
}

#[test]
fn test_failed_normalization_leaks_no_repeatone_origins() {
    use adze_ir::{AliasSequence, GrammarError};
    let mut g = fixture();
    let rule = &mut g.rules.get_mut(&SymbolId(10)).unwrap()[0];
    rule.rhs = vec![
        Symbol::RepeatOne(Box::new(named(11))),
        Symbol::Sequence(vec![term(2), term(3)]),
    ];
    rule.fields = vec![(FieldId(1), 0)];
    g.alias_sequences.insert(
        ProductionId(0),
        AliasSequence {
            aliases: vec![None, Some("wide".to_owned())],
        },
    );
    let before = g.clone();
    assert!(matches!(
        g.try_normalize_with_repeat_field_origins(),
        Err(GrammarError::AliasOnExpandedSequence { .. })
    ));
    assert_eq!(g, before);
}
