//! A normalized helper graph can be much deeper than any parser stack.
//! Keep schema resolution independent of the native thread stack.
use adze_ir::{FieldId, Grammar, ProductionId, Rule, Symbol, SymbolId, builder::GrammarBuilder};
use adze_tablegen::{
    NodeTypesGenerator,
    field_schema::{FieldSemantics, child_semantics_for_grammar, field_semantics_for_grammar},
};
use adze_tool::{BuildOptions, build_parser};

fn small_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

fn base() -> (Grammar, SymbolId, SymbolId) {
    let mut g = GrammarBuilder::new("transparent")
        .token("word", "/[a-z]+/")
        .rule("source_file", vec!["word"])
        .start("source_file")
        .try_build()
        .unwrap();
    g.fields.insert(FieldId(1), "part".into());
    let root = g.explicit_start_symbol().unwrap();
    let word = g.find_symbol_by_name("word").unwrap();
    (g, root, word)
}

// Construct a flat grammar directly. No nested Symbol, normalizer or
// generated copy can be responsible for a failure during this traversal.
fn chain(count: u16, field_at: Option<u16>) -> (Grammar, SymbolId, SymbolId) {
    let (mut g, root, word) = base();
    let mut next = Symbol::Terminal(word);
    for slot in 1..=count {
        let id = SymbolId(20 + slot);
        g.add_rule(Rule {
            lhs: id,
            rhs: vec![next],
            fields: if field_at == Some(slot) {
                vec![(FieldId(1), 0)]
            } else {
                Vec::new()
            },
            precedence: None,
            associativity: None,
            production_id: ProductionId(id.0),
        });
        next = Symbol::NonTerminal(id);
    }
    let rule = &mut g.rules.get_mut(&root).unwrap()[0];
    rule.rhs = vec![next];
    if field_at == Some(0) {
        rule.fields.push((FieldId(1), 0));
    }
    g.refresh_production_ids().unwrap();
    (g, root, word)
}

fn leaf(word: SymbolId) -> FieldSemantics {
    FieldSemantics {
        required: true,
        multiple: false,
        targets: vec![Symbol::Terminal(word)],
    }
}

#[test]
fn deep_explicit_field_selects_one_required_leaf() {
    small_stack(|| {
        let (g, root, word) = chain(4096, Some(0));
        assert_eq!(field_semantics_for_grammar(&g)[&root]["part"], leaf(word));
        assert!(!child_semantics_for_grammar(&g).contains_key(&root));
    });
}

#[test]
fn deep_hoist_preserves_the_field_and_excludes_the_named_child() {
    small_stack(|| {
        let (g, root, word) = chain(4096, Some(1));
        assert_eq!(field_semantics_for_grammar(&g)[&root]["part"], leaf(word));
        assert!(!child_semantics_for_grammar(&g).contains_key(&root));
    });
}

#[test]
fn deep_unbound_child_reaches_node_types_without_inventing_a_field() {
    small_stack(|| {
        let (g, root, word) = chain(4096, None);
        assert_eq!(child_semantics_for_grammar(&g)[&root], leaf(word));
        let json: serde_json::Value =
            serde_json::from_str(&NodeTypesGenerator::new(&g).generate().unwrap()).unwrap();
        let node = json
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["type"] == "source_file")
            .unwrap();
        assert_eq!(node["children"]["types"][0]["type"], "word");
        assert!(
            node.get("fields")
                .is_none_or(|v| v.as_object().is_some_and(|m| m.is_empty()))
        );
    });
}

#[test]
fn public_builder_accepts_normalized_deep_choice_with_and_without_a_field() {
    small_stack(|| {
        let dir = tempfile::tempdir().unwrap();
        for bind in [true, false] {
            let (mut g, root, _) = base();
            let rule = &mut g.rules.get_mut(&root).unwrap()[0];
            if bind {
                rule.fields.push((FieldId(1), 0));
            }
            rule.rhs[0] = (0..1024).fold(rule.rhs[0].clone(), |s, _| Symbol::Choice(vec![s]));
            g.try_normalize().unwrap();
            assert_eq!(g.all_rules().count(), 1025);
            let result = build_parser(
                g,
                BuildOptions {
                    out_dir: dir.path().display().to_string(),
                    compress_tables: bind,
                    emit_artifacts: false,
                },
            )
            .unwrap();
            assert!(!std::fs::read(&result.parser_path).unwrap().is_empty());
            let json: serde_json::Value = serde_json::from_str(&result.node_types_json).unwrap();
            let node = json
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["type"] == "source_file")
                .unwrap();
            let fact = if bind {
                &node["fields"]["part"]
            } else {
                &node["children"]
            };
            assert_eq!(fact["required"], true);
            assert_eq!(fact["multiple"], false);
            assert_eq!(fact["types"][0]["type"], "word");
        }
    });
}

// Two equivalent alternatives at each layer describe 2^36 derivations.
// A path tree walk would re-expand the same acyclic suffix for every one.
#[test]
fn shared_suffix_expands_once_without_multiplying_occurrences() {
    let (mut g, root, word) = chain(36, Some(1));
    for id in 22..=56 {
        let second = g.rules[&SymbolId(id)][0].clone();
        g.add_rule(second);
    }
    g.refresh_production_ids().unwrap();
    for _ in 0..2 {
        assert_eq!(field_semantics_for_grammar(&g)[&root]["part"], leaf(word));
        assert!(!child_semantics_for_grammar(&g).contains_key(&root));
        g.rules.reverse();
    }
    g.rules.get_mut(&SymbolId(21)).unwrap()[0].fields.clear();
    assert_eq!(child_semantics_for_grammar(&g)[&root], leaf(word));
}

#[test]
fn a_cycle_cut_for_one_entry_is_not_a_cached_answer_for_another() {
    let (mut g, root, word) = chain(2, None);
    let (left, right) = (SymbolId(21), SymbolId(22));
    let other = SymbolId(205);
    let mut extra = g.tokens[&word].clone();
    extra.name = "decimal".into();
    extra.pattern = adze_ir::TokenPattern::Regex("[0-9]+".into());
    g.tokens.insert(other, extra);
    for (owner, target) in [
        (left, Symbol::NonTerminal(right)),
        (right, Symbol::Terminal(other)),
    ] {
        let mut alternative = g.rules[&owner][0].clone();
        alternative.rhs = vec![target];
        g.add_rule(alternative);
    }
    g.fields.insert(FieldId(2), "other".into());
    let rule = &mut g.rules.get_mut(&root).unwrap()[0];
    rule.rhs = vec![Symbol::NonTerminal(left), Symbol::NonTerminal(right)];
    rule.fields = vec![(FieldId(1), 0), (FieldId(2), 1)];
    g.refresh_production_ids().unwrap();
    let expected = FieldSemantics {
        required: true,
        multiple: true,
        targets: vec![Symbol::Terminal(word), Symbol::Terminal(other)],
    };
    for _ in 0..2 {
        let fields = field_semantics_for_grammar(&g);
        for name in ["part", "other"] {
            assert_eq!(fields[&root][name], expected);
        }
        g.rules.get_mut(&root).unwrap()[0].rhs.reverse();
    }
}

// A normalized repeat-one has a single item in the base alternative
// and a recursive edge plus item in the step. A field can claim each
// independently. The named child excludes exactly the claimed positions.
#[test]
fn repeat_contributions_follow_their_own_binding_in_both_directions() {
    for left in [false, true] {
        for (bind_base, bind_edge, bind_item, required, multiple) in [
            (false, false, false, true, true),
            (true, false, false, false, true),
            (false, false, true, true, false),
            (false, true, false, true, false),
            (false, true, true, false, false),
            (true, true, false, false, false),
        ] {
            let (mut g, root, word) = chain(1, bind_base.then_some(1));
            let helper = SymbolId(21);
            let mut step = g.rules[&helper][0].clone();
            step.fields.clear();
            step.rhs
                .insert(usize::from(!left), Symbol::NonTerminal(helper));
            if bind_edge {
                step.fields.push((FieldId(1), usize::from(!left)));
            }
            if bind_item {
                step.fields.push((FieldId(1), usize::from(left)));
            }
            g.add_rule(step);
            g.refresh_production_ids().unwrap();
            let expected = FieldSemantics {
                required,
                multiple,
                ..leaf(word)
            };
            assert_eq!(child_semantics_for_grammar(&g)[&root], expected);
        }
    }
}

#[test]
fn a_hoist_through_a_cycle_does_not_hide_the_second_occurrence() {
    let (mut g, root, word) = chain(2, Some(1));
    let (left, right) = (SymbolId(21), SymbolId(22));
    // left -> part:word | right, right -> left | word
    let mut a = g.rules[&left][0].clone();
    a.rhs[0] = Symbol::NonTerminal(right);
    a.fields.clear();
    g.add_rule(a);
    let mut b = g.rules[&right][0].clone();
    b.rhs[0] = Symbol::Terminal(word);
    g.add_rule(b);
    let rule = &mut g.rules.get_mut(&root).unwrap()[0];
    rule.rhs = vec![Symbol::NonTerminal(left), Symbol::NonTerminal(right)];
    g.refresh_production_ids().unwrap();
    for _ in 0..2 {
        assert_eq!(
            field_semantics_for_grammar(&g)[&root]["part"],
            FieldSemantics {
                required: false,
                multiple: true,
                ..leaf(word)
            }
        );
        g.rules.get_mut(&root).unwrap()[0].rhs.reverse();
    }
}

#[test]
fn repeat_item_comparison_borrows_deep_unnormalized_trees() {
    small_stack(|| {
        let (mut g, root, word) = chain(1, Some(0));
        let helper = SymbolId(21);
        let nested = || (0..8192).fold(Symbol::Terminal(word), |s, _| Symbol::Sequence(vec![s]));
        let mut step = g.rules[&helper][0].clone();
        g.rules.get_mut(&helper).unwrap()[0].rhs = vec![nested()];
        step.rhs = vec![Symbol::NonTerminal(helper), nested()];
        g.add_rule(step);
        let facts = field_semantics_for_grammar(&g);
        // Isolate analysis from the caller's teardown of the raw IR.
        for rule in g.rules.get_mut(&helper).unwrap() {
            let mut item = rule.rhs.pop().unwrap();
            while let Symbol::Sequence(mut items) = item {
                item = items.pop().unwrap();
            }
        }
        assert_eq!(
            facts[&root]["part"],
            FieldSemantics {
                multiple: true,
                ..leaf(word)
            }
        );
    });
}
