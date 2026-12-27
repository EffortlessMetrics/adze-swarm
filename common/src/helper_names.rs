//! Names of the rules that the generator adds for fields.

use crate::{
    FieldThenParams, NameValueExpr, declared_field_name, is_skipped_field, try_extract_inner_type,
};
use std::collections::{HashMap, HashSet};
use syn::{Expr, ExprLit, Lit, Token, punctuated::Punctuated};

/// Per-position overrides for private field rules. The generator and
/// Tree-sitter dispatch must agree on names even when an explicit label
/// is also a Rust field name or a tuple's positional fallback.
pub fn generated_field_helpers(
    path: &str,
    fields: &syn::Fields,
    inline_operators: bool,
) -> syn::Result<HashMap<usize, String>> {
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
    let wrappers = HashSet::from(["Spanned", "Box", "Option"]);
    let mut suffixes = Vec::new();
    let mut prefix = String::new();
    let mut current = field;
    let mut delimiter;
    // Only a mandatory token is written into a precedence rule directly.
    // Optional and repeated ones keep a rule of their own.
    let transparent = HashSet::from(["Spanned", "Box"]);
    let optional = try_extract_inner_type(&field.ty, "Option", &transparent).1;
    let repeated = try_extract_inner_type(&field.ty, "Vec", &wrappers).1;
    let inline_operators = inline_operators && !optional && !repeated;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_names_preserve_existing_rules_and_avoid_positional_collisions() -> syn::Result<()> {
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
            HashMap::from([(1, "value_1__".to_string())])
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

    #[test]
    fn optional_precedence_tokens_need_rules_of_their_own() -> syn::Result<()> {
        let row: syn::ItemStruct = syn::parse_quote! {
            struct Row {
                #[adze::field("sign")] #[adze::leaf(text = "+")] plus: Option<()>,
                #[adze::field("sign")] #[adze::leaf(text = "-")] minus: Spanned<Option<()>>,
                #[adze::field("sign")] #[adze::leaf(text = "*")] times: (),
            }
        };
        assert_eq!(
            generated_field_helpers("Row", &row.fields, true)?,
            HashMap::from([(0, "sign_0".to_string()), (1, "sign_1".to_string())])
        );
        Ok(())
    }
}
