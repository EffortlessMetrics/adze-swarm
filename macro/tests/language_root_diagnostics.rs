//! Regression contract for #1130 (unsupported attribute placement):
//! a second `#[adze::language]` root must fail real macro expansion at the
//! offending declaration instead of silently keeping only the first root.
//! These are expansion-level tests, not downstream rustc/runtime qualification.

#[path = "../src/errors.rs"]
mod errors;
#[path = "../src/expansion.rs"]
mod expansion;

use quote::ToTokens;
use syn::ItemMod;

fn expand(source: &str) -> syn::Result<ItemMod> {
    let module = syn::parse_str(source).expect("fixture must have valid outer Rust syntax");
    expansion::expand_grammar(module)
}

fn error_on_line(source: &str, line: usize) -> syn::Error {
    let error = expand(source).expect_err("a second language root must fail real macro expansion");
    assert_eq!(
        error.span().start().line,
        line,
        "error must point to the duplicate root, not the grammar macro call: {error}"
    );
    error
}

#[test]
fn test_authoring_duplicate_language_root_reports_the_second_root() {
    let source = "#[adze::grammar(\"dup_root\")]\nmod grammar {\n    #[adze::language]\n    pub struct First {\n        pub value: u16,\n    }\n    #[adze::language]\n    pub struct Second {\n        pub value: u16,\n    }\n}";
    let error = error_on_line(source, 7);
    let message = error.to_string();
    for fact in ["duplicate", "#[adze::language]", "First", "Second"] {
        assert!(message.contains(fact), "{message}");
    }
}

#[test]
fn test_authoring_duplicate_language_root_across_enum_and_struct() {
    let source = "#[adze::grammar(\"dup_root_mixed\")]\nmod grammar {\n    #[adze::language]\n    pub struct First {\n        pub value: u16,\n    }\n    #[adze::language]\n    pub enum Second {\n        Value(u16),\n    }\n}";
    let error = error_on_line(source, 7);
    let message = error.to_string();
    for fact in ["duplicate", "First", "Second"] {
        assert!(message.contains(fact), "{message}");
    }
}

#[test]
fn test_authoring_single_language_root_still_expands() {
    let source = "#[adze::grammar(\"single_root\")]\nmod grammar {\n    #[adze::language]\n    pub struct Only {\n        pub value: u16,\n    }\n}";
    let output = expand(source).expect("one language root is valid");
    assert!(
        output.to_token_stream().to_string().contains("struct Only"),
        "valid single-root grammar must still expand"
    );
}
