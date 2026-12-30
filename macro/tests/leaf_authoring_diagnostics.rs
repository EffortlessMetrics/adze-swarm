//! Regression contract for #1130, using the real macro expansion implementation.
//! These are expansion-level tests, not downstream rustc/runtime qualification.

#[path = "../src/errors.rs"]
mod errors;
#[path = "../src/expansion.rs"]
mod expansion;

use quote::ToTokens;
use syn::ItemMod;

fn numeric_field(attribute: &str) -> String {
    format!(
        "#[adze::grammar(\"authoring_diag\")]\nmod grammar {{\n    #[adze::language]\n    pub struct Number {{\n        {attribute}\n        pub value: u16,\n    }}\n}}"
    )
}

fn expand(source: &str) -> syn::Result<ItemMod> {
    let module = syn::parse_str(source).expect("fixture must have valid outer Rust syntax");
    expansion::expand_grammar(module)
}

fn error_on_line(source: &str, line: usize) -> syn::Error {
    let error = expand(source).expect_err("invalid leaf must fail real macro expansion");
    assert_eq!(
        error.span().start().line,
        line,
        "error must point to the user's leaf, not the grammar macro call: {error}"
    );
    error
}

#[test]
fn test_authoring_malformed_fallible_field_reports_its_source() {
    let source = numeric_field(r##"#[adze::leaf(pattern = "[0-9]+", try_transform =)]"##);
    error_on_line(&source, 5);
}

#[test]
fn test_authoring_missing_comma_is_not_silently_ignored() {
    let source = numeric_field(
        r##"#[adze::leaf(pattern = "[0-9]+" try_transform = |s| s.parse::<u16>())]"##,
    );
    error_on_line(&source, 5);
}

#[test]
fn test_authoring_conflicting_transforms_report_the_leaf_not_call_site() {
    let source = numeric_field(
        r##"#[adze::leaf(pattern = "[0-9]+", transform = |s: &str| s.len() as u16, try_transform = |s| s.parse::<u16>())]"##,
    );
    let error = error_on_line(&source, 5);
    assert!(error.to_string().contains("transform"));
    assert!(error.to_string().contains("try_transform"));
}

#[test]
fn test_authoring_malformed_unit_struct_leaf_reports_its_source() {
    let source = "#[adze::grammar(\"unit_diag\")]\nmod grammar {\n    #[adze::language]\n    #[adze::leaf(text = \"ok\", try_transform =)]\n    pub struct Token;\n}";
    error_on_line(source, 4);
}

#[test]
fn test_authoring_malformed_unit_variant_leaf_reports_its_source() {
    let source = "#[adze::grammar(\"variant_diag\")]\nmod grammar {\n    #[adze::language]\n    pub enum Token {\n        #[adze::leaf(text = \"ok\", try_transform =)]\n        Ok,\n    }\n}";
    error_on_line(source, 5);
}

#[test]
fn test_authoring_malformed_single_field_variant_leaf_reports_its_source() {
    let source = "#[adze::grammar(\"variant_value_diag\")]\nmod grammar {\n    #[adze::language]\n    pub enum Number {\n        #[adze::leaf(pattern = \"[0-9]+\", try_transform =)]\n        Value(u16),\n    }\n}";
    error_on_line(source, 5);
}

#[test]
fn test_authoring_unknown_leaf_parameter_is_not_silently_ignored() {
    let source = numeric_field(r##"#[adze::leaf(pattren = "[0-9]+")]"##);
    let error = error_on_line(&source, 5);
    assert!(error.to_string().contains("pattren"), "{error}");
    assert!(error.to_string().contains("pattern"), "{error}");
}

#[test]
fn test_authoring_duplicate_leaf_parameter_is_not_first_wins() {
    let source = numeric_field(r##"#[adze::leaf(pattern = "[0-9]+", pattern = "[a-z]+")]"##);
    let error = error_on_line(&source, 5);
    assert!(error.to_string().contains("duplicate"), "{error}");
    assert!(error.to_string().contains("pattern"), "{error}");
}

#[test]
fn test_authoring_duplicate_transform_is_not_first_wins() {
    let source = numeric_field(
        r##"#[adze::leaf(pattern = "[0-9]+", transform = |s: &str| s.len() as u16, transform = |s: &str| 0)]"##,
    );
    let error = error_on_line(&source, 5);
    assert!(error.to_string().contains("duplicate"), "{error}");
}

#[test]
fn test_authoring_duplicate_leaf_attribute_is_not_first_wins() {
    let source = numeric_field(
        "#[adze::leaf(pattern = \"[0-9]+\")]\n        #[adze::leaf(pattern = \"[a-z]+\")]",
    );
    let error = error_on_line(&source, 6);
    assert!(error.to_string().contains("duplicate"), "{error}");
}

#[test]
fn test_authoring_duplicate_skip_attribute_is_not_first_wins() {
    // The second value can be valid, equal to the first or malformed.
    for second in ["(13)", "(7)", "(,)", ""] {
        let source = numeric_field(&format!("#[adze::skip(7)]\n        #[adze::skip{second}]"));
        let error = error_on_line(&source, 6);
        assert!(
            error.to_string().contains("duplicate `#[adze::skip]`"),
            "{error}"
        );
    }
}

#[test]
fn test_authoring_valid_conversion_forms_still_expand() {
    let fallible = numeric_field(
        r##"#[adze::leaf(pattern = "[0-9]+", try_transform = |s| s.parse::<u16>())]"##,
    );
    let output = expand(&fallible).expect("valid fallible leaf");
    assert!(output.to_token_stream().to_string().contains("try_extract"));

    let infallible = numeric_field(
        r##"#[adze::leaf(pattern = "[0-9]+", transform = |s: &str| s.len() as u16)]"##,
    );
    let output = expand(&infallible).expect("valid infallible leaf");
    assert!(
        output
            .to_token_stream()
            .to_string()
            .contains("extract_field")
    );
}

#[test]
fn test_authoring_valid_literal_unit_leaf_still_expands() {
    let source = r##"
#[adze::grammar("literal_control")]
mod grammar {
    #[adze::language]
    pub struct Token {
        #[adze::leaf(text = "ok")]
        token: (),
    }
}
"##;
    let output = expand(source).expect("valid literal unit field");
    assert!(
        output
            .to_token_stream()
            .to_string()
            .contains("struct Token")
    );
}

fn tuple_leaf(variant: &str, field: &str) -> String {
    format!(
        r#"#[adze::grammar("tuple_leaf")]
mod grammar {{
    #[adze::language]
    pub enum Value {{
        {variant}
        Number(
            {field}
            u16,
        ),
    }}
}}"#
    )
}

#[test]
fn test_authoring_variant_and_tuple_field_cannot_both_declare_the_leaf() {
    let source = tuple_leaf(
        r#"#[adze::leaf(text = "42", try_transform = |_| Err::<u16, _>("reject"))]"#,
        r#"#[adze::leaf(text = "42", transform = |_| 42u16)]"#,
    );
    let error = error_on_line(&source, 7);
    let message = error.to_string();
    for fact in ["duplicate", "Number", "adze::leaf"] {
        assert!(message.contains(fact), "{message}");
    }
}

#[test]
fn test_authoring_either_tuple_leaf_placement_preserves_conversion() {
    let leaf = r##"#[adze::leaf(pattern = "[0-9]+", try_transform = |s| s.parse::<u16>())]"##;
    for source in [tuple_leaf(leaf, ""), tuple_leaf("", leaf)] {
        let expanded = expand(&source).expect("one leaf declaration is valid");
        let tokens = expanded.to_token_stream().to_string();
        assert!(tokens.contains("WithTryLeaf"), "{tokens}");
    }
}

#[test]
fn test_authoring_skip_needs_exactly_one_value() {
    let skip = |attribute: &str| {
        numeric_field(&format!(
            "{attribute} pub seen: bool,\n        #[adze::leaf(pattern = \"[0-9]+\", try_transform = |s| s.parse::<u16>())]"
        ))
    };
    for attribute in [
        "#[adze::skip]",
        "#[adze::skip()]",
        "#[adze::skip(true, false)]",
    ] {
        let error = error_on_line(&skip(attribute), 5);
        assert!(
            error.to_string().contains("#[adze::skip(false)]"),
            "{error}"
        );
    }
    assert!(expand(&skip("#[adze::skip(false)]")).is_ok());
}
