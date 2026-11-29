//! Witness for single-line suites (`def hello(): pass`).
//!
//! Grammar-representation claim only: the generated language must contain a
//! `Suite` choice whose `Inline` form is a `;`-separated list of simple
//! statements on the same line as the `:`, alongside the newline-led block
//! form used by `def hello():\n    pass\n`.
//!
//! Exact non-claim: end-to-end parsing of any Python source (including the
//! indented form) is not claimed here. It remains blocked by GH-74 — the
//! pure parser currently fails even `pass\n` at EOF (`expected [..], found 0`)
//! and `parser_v4` refuses this conflicted table. The ignored test below pins
//! that non-claim until GH-74 is fixed, at which point it should be enabled.

fn symbol_names() -> Vec<String> {
    let lang = adze_python::get_language();
    // SAFETY: LANGUAGE is a generated static; symbol_names has symbol_count entries.
    unsafe {
        std::slice::from_raw_parts(lang.symbol_names, lang.symbol_count as usize)
            .iter()
            .map(|&p| {
                if p.is_null() {
                    String::new()
                } else {
                    std::ffi::CStr::from_ptr(p as *const i8)
                        .to_string_lossy()
                        .into_owned()
                }
            })
            .collect()
    }
}

#[test]
fn test_inline_suite_represented_in_generated_language() {
    let names = symbol_names();
    for expected in ["Suite", "InlineSuite", "BlockSuite"] {
        assert!(
            names.iter().any(|n| n == expected),
            "generated language must contain {expected}; names: {names:?}"
        );
    }
    // The inline form carries simple statements (not full newline-led statements).
    for expected in [
        "InlineSuite_statements_vec_contents",
        "InlineSuite_statements_vec_delimiter",
        "InlineSuite__newline",
        // CPython allows one trailing `;` (`def f(): pass;`).
        "InlineSuite__trailing_semicolon",
        "BlockSuite__newline",
    ] {
        assert!(
            names.iter().any(|n| n == expected),
            "generated language must contain {expected}; names: {names:?}"
        );
    }
    // Compound statements no longer hard-code `:` + newline + Block directly:
    // the direct newline leaf on FunctionDefinition is replaced by Suite.
    assert!(
        !names.iter().any(|n| n == "FunctionDefinition__newline"),
        "FunctionDefinition must route through Suite, not a direct newline: {names:?}"
    );
    assert!(
        names.iter().any(|n| n == "Block"),
        "indented Block form must be retained: {names:?}"
    );
}

#[test]
#[ignore = "non-claim: end-to-end Python parsing blocked by GH-74 (EOF/parser_v4 conflict); enable when GH-74 fixed"]
fn test_inline_suite_parses_end_to_end() {
    let trailing =
        adze_python::parse("def hello(): pass;\n").expect("parse trailing-semicolon suite");
    assert!(!trailing.has_error());
    let node = adze_python::parse("def hello(): pass\n").expect("parse inline suite");
    assert!(!node.has_error());
    let indented = adze_python::parse("def hello():\n    pass\n").expect("parse indented suite");
    assert!(!indented.has_error());
}
