// Common crate is pure-Rust - no unsafe needed
#![forbid(unsafe_code)]
#![cfg_attr(feature = "strict_docs", deny(missing_docs))]
#![cfg_attr(not(feature = "strict_docs"), allow(missing_docs))]

//! Shared utility entrypoint for macro and tool parsing behavior.

mod alternatives;
mod helper_names;
mod leaf;
pub mod syntax;

pub use alternatives::{
    TokenTypes, identical_variants, is_non_empty_list, name_indistinct_variants,
    sole_token_container,
};
#[doc(hidden)]
pub use helper_names::generated_field_helpers;
#[doc(hidden)]
pub use leaf::{check_fields, check_leaf, check_variant, leaf_params};
pub use syntax::*;

/// Per-grammar Cargo marker shared by the C generator and macro.
///
/// Hex retains case on hosts with case-insensitive environment keys and
/// keeps arbitrary grammar text out of Cargo build-script directives.
#[doc(hidden)]
pub fn generated_c_wrapper_key(name: &str) -> String {
    use std::fmt::Write;
    let mut key = String::from("ADZE_C_WRAPPER_V1_");
    for byte in name.bytes() {
        // Appending to a String cannot fail.
        let _ = write!(key, "{byte:02X}");
    }
    key
}

#[test]
fn generated_c_wrapper_keys_preserve_identity() {
    assert_eq!(generated_c_wrapper_key("aAλ"), "ADZE_C_WRAPPER_V1_6141CEBB");
    assert_ne!(generated_c_wrapper_key("a"), generated_c_wrapper_key("A"));
}

/// Canonical public token-kind name for an inline regex leaf.
///
/// Generation and typed extraction share this name so dispatch follows the
/// selected native token identity rather than re-evaluating the regex.
pub fn pattern_token_name(pattern: &str) -> String {
    format!("/{pattern}/")
}

/// Hidden diagnostic token name for a wrapped regex pattern rule.
#[must_use]
pub fn hidden_pattern_token_name(pattern: &str) -> String {
    format!("_/{pattern}/")
}

/// Whether a variant explicitly requires its named intermediate rule.
///
/// ADR 0003 retains wrappers for `no_inline` and precedence attributes. Tool
/// lowering and macro extraction share this policy so wrapped leaves cannot
/// fall through to a sibling's inline token dispatch.
pub fn variant_has_explicit_wrapper(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path() == &syn::parse_quote!(adze::no_inline)
            || attr.path() == &syn::parse_quote!(adze::prec)
            || attr.path() == &syn::parse_quote!(adze::prec_left)
            || attr.path() == &syn::parse_quote!(adze::prec_right)
            || attr.path() == &syn::parse_quote!(adze::prec_dynamic)
    })
}

/// Read the field label shared by grammar emission and named-field extraction.
/// An invalid declaration must not silently select the Rust identifier.
pub fn declared_field_name(attrs: &[syn::Attribute]) -> syn::Result<Option<String>> {
    let mut labels = attrs
        .iter()
        .filter(|attr| attr.path() == &syn::parse_quote!(adze::field));
    let Some(label) = labels.next() else {
        return Ok(None);
    };
    if let Some(duplicate) = labels.next() {
        return Err(syn::Error::new_spanned(
            duplicate,
            "duplicate `#[adze::field]` attribute",
        ));
    }
    Ok(Some(label.parse_args::<syn::LitStr>()?.value()))
}

/// The label a named field has in the grammar: its `#[adze::field]` name, or
/// its Rust name. A field written `r#type` is labelled `type`, because `#`
/// cannot appear in a query or in generated C. `None` for a tuple field
/// without a declared label.
pub fn field_label(field: &syn::Field) -> syn::Result<Option<String>> {
    use syn::ext::IdentExt;
    Ok(declared_field_name(&field.attrs)?
        .or_else(|| field.ident.as_ref().map(|name| name.unraw().to_string())))
}

/// The label of a tuple field without a declared one: the rule of its struct
/// or variant, and its position. A raw name loses its `r#` here too.
#[must_use]
pub fn positional_label(path: &str, index: usize) -> String {
    format!("{}_{index}", path.replace("r#", ""))
}

/// Whether the constructor supplies this field without consuming a child.
pub fn is_skipped_field(field: &syn::Field) -> bool {
    field
        .attrs
        .iter()
        .any(|attr| attr.path() == &syn::parse_quote!(adze::skip))
}

/// Count children emitted for the constructor, excluding skipped metadata.
pub fn parsed_field_count(fields: &syn::Fields) -> usize {
    fields
        .iter()
        .filter(|field| !is_skipped_field(field))
        .count()
}
