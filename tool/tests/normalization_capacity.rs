//! Public compiler boundaries must propagate normalization capacity errors (#1059).

use adze_glr_core::{FirstFollowSets, GLRError};
use adze_ir::{Grammar, GrammarError, Symbol, builder::GrammarBuilder};
use adze_tool::{BuildOptions, build_parser};

fn over_capacity() -> Grammar {
    let mut grammar = GrammarBuilder::new("capacity")
        .token("word", "x")
        .rule("root", vec!["word"])
        .start("root")
        .try_build()
        .unwrap();
    let root = grammar.start_symbol().unwrap();
    let item = &mut grammar.rules[&root][0].rhs[0];
    // The helper count still fits in usize, but the production demand
    // doubles it. Neither counter should unwind before the symbol check.
    *item = (0..usize::BITS).fold(item.clone(), |s, _| Symbol::RepeatOne(Box::new(s)));
    grammar
}

#[test]
fn first_follow_refuses_excessive_demand_without_changing_the_grammar() {
    let mut grammar = over_capacity();
    let before = grammar.clone();
    assert!(matches!(
        FirstFollowSets::compute(&grammar),
        Err(GLRError::GrammarError(GrammarError::SymbolSpaceExhausted))
    ));
    assert!(matches!(
        FirstFollowSets::compute_normalized(&mut grammar),
        Err(GLRError::GrammarError(GrammarError::SymbolSpaceExhausted))
    ));
    assert_eq!(grammar, before);
}

#[test]
fn parser_builder_preserves_the_capacity_error_without_writing_output() {
    let output = tempfile::tempdir().unwrap();
    let err = build_parser(
        over_capacity(),
        BuildOptions {
            out_dir: output.path().to_string_lossy().into_owned(),
            ..BuildOptions::default()
        },
    )
    .unwrap_err();
    assert!(
        matches!(
            err.downcast_ref::<GLRError>(),
            Some(GLRError::GrammarError(GrammarError::SymbolSpaceExhausted))
        ),
        "{err:#}"
    );
    assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
}
