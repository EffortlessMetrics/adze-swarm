//! An explicit analysis start must name a rule before normalization rewrites the grammar.
use adze_glr_core::{
    FirstFollowSets, GLRError, ItemSetCollection, build_lr1_automaton,
    lib_v2::build_lr1_automaton_v2,
};
use adze_ir::{Grammar, GrammarError, Symbol, SymbolId, builder::GrammarBuilder};

fn grammar(start: &str) -> Grammar {
    GrammarBuilder::new("start_admission")
        .token("word", "x")
        .rule("root", vec!["word"])
        .start(start)
        .try_build()
        .unwrap()
}

#[test]
fn explicit_start_without_a_rule_fails_before_rewriting() {
    for name in ["rooot", "word", "empty"] {
        let mut grammar = grammar(name);
        let requested = grammar.explicit_start_symbol().unwrap();
        if name == "empty" {
            grammar.rules.insert(requested, vec![]);
        }
        let root = grammar.find_symbol_by_name("root").unwrap();
        let rhs = &mut grammar.rules[&root][0].rhs;
        rhs[0] = Symbol::Optional(Box::new(rhs[0].clone()));
        let before = grammar.clone();
        assert!(
            matches!(
                FirstFollowSets::compute_normalized(&mut grammar),
                Err(GLRError::GrammarError(GrammarError::UnresolvedSymbol(id))) if id == requested
            ),
            "start {name}"
        );
        assert_eq!(grammar, before);
    }
}

#[test]
fn start_bucket_must_contain_a_production_for_the_declared_symbol() {
    let mut grammar = grammar("other");
    let requested = grammar.explicit_start_symbol().unwrap();
    let root = grammar.find_symbol_by_name("root").unwrap();
    // A manually built or deserialized grammar can key a rule by the wrong
    // symbol. Rebuilding the map by rule.lhs would silently lose this start.
    let misplaced = grammar.rules.shift_remove(&root).unwrap();
    grammar.rules.insert(requested, misplaced);
    let before = grammar.clone();

    assert!(matches!(
        grammar.try_normalize(),
        Err(GrammarError::UnresolvedSymbol(id)) if id == requested
    ));
    assert_eq!(grammar, before);
    assert!(matches!(
        FirstFollowSets::compute_normalized(&mut grammar),
        Err(GLRError::GrammarError(GrammarError::UnresolvedSymbol(id))) if id == requested
    ));
    assert_eq!(grammar, before);
}

#[test]
fn explicit_and_legacy_starts_accept_the_same_word() {
    let mut grammar = grammar("root");
    let root = grammar.explicit_start_symbol().unwrap();
    let word = grammar.tokens.keys().copied().next().unwrap();
    for start in [Some(root), None] {
        grammar.start_symbol = start;
        let sets = FirstFollowSets::compute(&grammar).unwrap();
        assert!(!sets.is_nullable(root));
        assert!(sets.first(root).unwrap().contains(usize::from(word.0)));
        assert!(sets.follow(root).unwrap().contains(0));
        assert!(
            !ItemSetCollection::build_canonical_collection(&grammar, &sets)
                .sets
                .is_empty()
        );
        for build in [build_lr1_automaton, build_lr1_automaton_v2] {
            assert_eq!(build(&grammar, &sets).unwrap().start_symbol, root);
        }
    }
}

#[test]
fn invalid_start_never_falls_back_to_the_first_rule_in_lr_construction() {
    let mut grammar = grammar("root");
    let sets = FirstFollowSets::compute(&grammar).unwrap();
    let root = grammar.start_symbol().unwrap();
    let missing = SymbolId(99);
    grammar.set_start_symbol(missing);

    // A caller can hold FIRST/FOLLOW from an earlier, valid grammar.
    // Construction must check the current start even in that case.
    for bucket in [None, Some(vec![]), Some(grammar.rules[&root].clone())] {
        let mut invalid = grammar.clone();
        if let Some(rules) = bucket {
            invalid.rules.insert(missing, rules);
        }
        for build in [build_lr1_automaton, build_lr1_automaton_v2] {
            match build(&invalid, &sets) {
                Err(GLRError::GrammarError(GrammarError::UnresolvedSymbol(id))) => {
                    assert_eq!(id, missing);
                }
                Err(other) => panic!("unexpected error for {missing:?}: {other}"),
                Ok(table) => panic!(
                    "accepted start {:?} instead of rejecting {missing:?}",
                    table.start_symbol
                ),
            }
        }
        let collection = ItemSetCollection::build_canonical_collection(&invalid, &sets);
        assert!(collection.sets.is_empty());
        assert!(collection.goto_table.is_empty());
    }
}
