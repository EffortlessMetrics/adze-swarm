use adze_glr_core::{FirstFollowSets, GLRError, build_lr1_automaton};
use adze_ir::{Grammar, GrammarError, SymbolId};

#[test]
fn error_roundtrip_propagates_failure() {
    let g = Grammar::default();

    let ff = FirstFollowSets::compute(&g).unwrap();
    let pt = build_lr1_automaton(&g, &ff);

    let original = pt.as_ref().unwrap_err().to_string();
    assert!(!original.trim().is_empty());

    // Propagate the construction error via From without losing its reason.
    let err = (|| -> adze_tablegen::Result<()> {
        let _pt = pt?; // GLRError -> TableGenError
        Ok(())
    })()
    .unwrap_err();

    let adze_tablegen::TableGenError::Glr(cause) = err else {
        panic!("expected the original GLR construction failure: {err}");
    };
    assert!(matches!(
        cause,
        GLRError::GrammarError(GrammarError::UnresolvedSymbol(SymbolId(0)))
    ));
    assert_eq!(cause.to_string(), original);
}
