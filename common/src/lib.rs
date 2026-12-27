// Common crate is pure-Rust - no unsafe needed
#![forbid(unsafe_code)]
#![cfg_attr(feature = "strict_docs", deny(missing_docs))]
#![cfg_attr(not(feature = "strict_docs"), allow(missing_docs))]

//! Shared utility entrypoint for macro and tool parsing behavior.

pub mod syntax;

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

/// Per-position overrides for private field rules. The generator and
/// Tree-sitter dispatch must agree on names even when an explicit label
/// is also a Rust field name or a tuple's positional fallback.
#[doc(hidden)]
pub fn generated_field_helpers(
    path: &str,
    fields: &syn::Fields,
    inline_operators: bool,
) -> syn::Result<std::collections::HashMap<usize, String>> {
    use std::collections::{HashMap, HashSet};

    let mut labels = Vec::new();
    let mut declared = HashMap::new();
    let mut seen = HashSet::new();
    for (i, field) in fields.iter().enumerate() {
        if is_skipped_field(field) {
            continue;
        }
        let label = if let Some(name) = declared_field_name(&field.attrs)? {
            *declared.entry(name.clone()).or_insert(0usize) += 1;
            name
        } else {
            field
                .ident
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("{path}_{i}"))
        };
        seen.insert(label.clone());
        labels.push((i, field, label));
    }
    if seen.len() == labels.len() {
        return Ok(HashMap::new());
    }

    // Reserve the rules actually emitted, not just bare labels. A
    // Vec<Tail> emits a contents rule, but only a matcher on its elements
    // needs the bare token name. A generated delimiter can need both.
    let mut reserved = HashSet::new();
    let mut claimed = HashMap::new();
    let mut pending = Vec::new();
    for (i, field, label) in labels {
        let suffixes = field_rule_suffixes(field, inline_operators);
        if suffixes.is_empty() {
            continue;
        }
        // Keep the established positional names for explicitly repeated
        // labels. Mixed labels can keep disjoint helper families unchanged.
        let explicit = declared.get(&label).is_some_and(|n| *n > 1);
        let used = claimed.entry(label.clone()).or_insert_with(HashSet::new);
        if explicit || suffixes.iter().any(|s| used.contains(s)) {
            pending.push((i, label, suffixes));
        } else {
            for suffix in suffixes {
                reserved.insert(format!("{label}{suffix}"));
                used.insert(suffix);
            }
        }
    }

    let mut helpers = HashMap::new();
    for (i, label, suffixes) in pending {
        let mut name = format!("{label}_{i}");
        while suffixes
            .iter()
            .any(|s| reserved.contains(&format!("{name}{s}")))
        {
            name.push('_');
        }
        reserved.extend(suffixes.iter().map(|s| format!("{name}{s}")));
        helpers.insert(i, name);
    }
    Ok(helpers)
}

fn field_rule_suffixes(field: &syn::Field, inline_operators: bool) -> Vec<String> {
    use syn::{Expr, ExprLit, Lit, Token, punctuated::Punctuated};

    let wrappers = std::collections::HashSet::from(["Spanned", "Box", "Option"]);
    let mut suffixes = Vec::new();
    let mut prefix = String::new();
    let mut current = field;
    let mut delimiter;
    loop {
        if let Some(params) = current
            .attrs
            .iter()
            .find(|a| a.path() == &syn::parse_quote!(adze::leaf))
            .and_then(|a| {
                a.parse_args_with(Punctuated::<NameValueExpr, Token![,]>::parse_terminated)
                    .ok()
            })
        {
            if inline_operators && prefix.is_empty() && params.iter().any(|p| {
                p.path == "text" && matches!(&p.expr, Expr::Lit(ExprLit { lit: Lit::Str(s), .. }) if s.value().len() <= 2)
            }) {
                break;
            }
            if params
                .iter()
                .any(|p| p.path == "text" || p.path == "pattern")
            {
                suffixes.push(prefix.clone());
            }
        }
        if !try_extract_inner_type(&current.ty, "Vec", &wrappers).1 {
            break;
        }
        suffixes.push(format!("{prefix}_vec_contents"));
        prefix.push_str("_vec_delimiter");
        let Some(next) = current
            .attrs
            .iter()
            .find(|a| a.path() == &syn::parse_quote!(adze::delimited))
            .and_then(|a| a.parse_args::<FieldThenParams>().ok())
            .map(|d| d.field)
        else {
            break;
        };
        delimiter = next;
        current = &delimiter;
    }
    suffixes
}

#[test]
fn helper_names_preserve_existing_rules_and_avoid_positional_collisions() -> syn::Result<()> {
    use std::collections::HashMap;
    let item: syn::ItemStruct = syn::parse_quote! {
        struct Row {
            #[adze::leaf(text = "#")] value: (),
            #[adze::field("value")] #[adze::leaf(text = "#")] second: (),
            #[adze::leaf(text = "!")] value_1: (),
            #[adze::leaf(text = "+")] value_1_: (),
            #[adze::field("value")] #[adze::skip] skipped: (),
        }
    };
    assert_eq!(
        generated_field_helpers("Row", &item.fields, false)?,
        HashMap::from([(1, "value_1__".to_string())])
    );

    let tuple: syn::ItemStruct = syn::parse_quote! {
        struct Pair(#[adze::leaf(text = "#")] (), #[adze::field("Pair_0")] #[adze::leaf(text = "#")] ());
    };
    assert_eq!(
        generated_field_helpers("Pair", &tuple.fields, false)?,
        HashMap::from([(1, "Pair_0_1".to_string())])
    );
    Ok(())
}

#[test]
fn mixed_reference_keeps_the_only_matcher_in_either_order() -> syn::Result<()> {
    let pairs: [syn::ItemStruct; 2] = [
        syn::parse_quote! {
            struct Pair {
                #[adze::field("value")] first: Option<Tail>,
                #[adze::leaf(text = "#")] value: (),
            }
        },
        syn::parse_quote! {
            struct Pair {
                #[adze::leaf(text = "#")] value: (),
                #[adze::field("value")] #[adze::leaf(transform = |s| s)] second: Tail,
            }
        },
    ];
    for pair in pairs {
        assert!(generated_field_helpers("Pair", &pair.fields, false)?.is_empty());
    }
    Ok(())
}

#[test]
fn renamed_vectors_reserve_all_generated_suffixes() -> syn::Result<()> {
    let row: syn::ItemStruct = syn::parse_quote! {
        struct Row {
            #[adze::leaf(text = "#")] value: (),
            #[adze::field("value")] #[adze::leaf(pattern = "x+")]
            #[adze::delimited(#[adze::leaf(text = ",")] ())]
            many: Vec<()>,
            #[adze::leaf(text = "+")] value_1_vec_contents: (),
            #[adze::leaf(text = "!")] value_1__vec_delimiter: (),
        }
    };
    assert_eq!(
        generated_field_helpers("Row", &row.fields, false)?,
        std::collections::HashMap::from([(1, "value_1__".to_string())])
    );
    // Short strings on a precedence production are emitted inline.
    assert!(generated_field_helpers("Row", &row.fields, true)?.is_empty());
    Ok(())
}

#[test]
fn vector_of_references_leaves_the_matcher_name_available() -> syn::Result<()> {
    let row: syn::ItemStruct = syn::parse_quote! {
        struct Row {
            #[adze::field("value")] many: Vec<Tail>,
            #[adze::leaf(text = "#")] value: (),
            #[adze::leaf(text = "!")] value_1: (),
        }
    };
    assert!(generated_field_helpers("Row", &row.fields, false)?.is_empty());
    Ok(())
}
