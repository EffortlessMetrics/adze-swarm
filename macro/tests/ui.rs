//! Compile the actual attribute macro. Invalid grammars must stop before
//! expansion needs a runtime. The corrected grammar goes through runtime
//! and tool in the existing pattern_leaf_native consumer.
#[test]
fn invalid_grammar_annotations() {
    let t = trybuild::TestCases::new();
    for case in [
        "invalid_grammar_missing_start",
        "invalid_grammar_name",
        "invalid_grammar_non_module",
        "invalid_grammar_repeated_root",
        "invalid_grammar_second_root",
        "invalid_grammar_conflicting_transforms",
    ] {
        t.compile_fail(format!("tests/ui/{case}.rs"));
    }
}
