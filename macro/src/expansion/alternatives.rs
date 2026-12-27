//! Resolve same-arity inline constructors from the selected syntax, before
//! evaluating a transform. The C backend and named wrappers have their own
//! discriminators.
use super::{NativeTerminal, gen_struct_or_variant, shape_arity, vector_field};
use adze_common::{is_skipped_field, try_extract_inner_type};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use std::collections::{BTreeMap, HashSet};
use syn::{Ident, ItemEnum, Result, Variant};

pub(super) fn inline_alternatives(item: &ItemEnum, kind: &Ident) -> Result<Vec<TokenStream>> {
    if !cfg!(feature = "pure-rust") {
        return Ok(Vec::new());
    }
    let mut groups = BTreeMap::<usize, Vec<&Variant>>::new();
    for variant in &item.variants {
        if let Some(arity @ 2..) = shape_arity(variant) {
            groups.entry(arity).or_default().push(variant);
        }
    }
    let mut selections = Vec::new();
    for (arity, arms) in groups {
        if arms.len() > 1 {
            let selection = select(&item.ident, kind, arity, &arms)?;
            selections.extend(selection);
        }
    }
    Ok(selections)
}

fn select(
    name: &Ident,
    kind: &Ident,
    arity: usize,
    arms: &[&Variant],
) -> Result<Option<TokenStream>> {
    // Test every mandatory token an alternative declares. These tests are
    // necessary conditions: the constructor that was parsed always passes its
    // own, so a sole winner is that constructor. Two winners are a tie.
    // A list or optional field occupies one slot even when it is empty, but
    // its content varies and cannot identify the constructor. A skipped Rust
    // field consumes no semantic child.
    let mut signatures = Vec::new();
    for arm in arms {
        let slots = arm
            .fields
            .iter()
            .filter(|field| !is_skipped_field(field))
            .map(|field| {
                let variable = vector_field(field)
                    || try_extract_inner_type(
                        &field.ty,
                        "Option",
                        &HashSet::from(["Spanned", "Box"]),
                    )
                    .1;
                (!variable)
                    .then(|| NativeTerminal::from_leaf(&field.attrs, false))
                    .flatten()
            })
            .collect::<Vec<_>>();
        // An alternative without any token would match every sibling.
        if slots.iter().all(Option::is_none) {
            return Ok(None);
        }
        signatures.push(slots);
    }
    let children = Ident::new("__adze_children", Span::mixed_site());
    let token_kind = Ident::new("__adze_token_kind", Span::mixed_site());
    let mut bindings = Vec::new();
    let mut predicates = vec![Vec::new(); arms.len()];
    let mut next = 0;
    for slot in 0..arity {
        let tokens = signatures
            .iter()
            .map(|slots| slots.get(slot).and_then(Option::as_ref))
            .collect::<Vec<_>>();
        if tokens.iter().all(Option::is_none) {
            continue;
        }
        let child = format_ident!("__adze_child_{slot}", span = Span::mixed_site());
        let skip = slot - next;
        next = slot + 1;
        let advance = if skip == 0 {
            quote! { next() }
        } else {
            quote! { nth(#skip) }
        };
        bindings.push(quote! { let #child = #children.#advance; });
        for (checks, token) in predicates.iter_mut().zip(tokens) {
            let Some(token) = token else { continue };
            let matches = token.matches(&token_kind, true);
            // A literal can share a hidden pattern's display spelling.
            // Check the selected terminal column without replaying a regex.
            let column = if matches!(token, NativeTerminal::HiddenPattern(_)) {
                quote! { is_ok() }
            } else {
                quote! { is_err() }
            };
            checks.push(quote! {
                #child.is_some_and(|node| {
                    let #token_kind = node.kind();
                    (#matches) && __ADZE_PATTERN_COLUMNS
                        .binary_search(&::core::primitive::usize::from(node.symbol)).#column
                })
            });
        }
    }
    let winner = Ident::new("__adze_winner", Span::mixed_site());
    let ambiguous = Ident::new("__adze_ambiguous", Span::mixed_site());
    let mut probes = Vec::new();
    let mut selected = Vec::new();
    for (index, (arm, tests)) in arms.iter().zip(predicates).enumerate() {
        let extract = gen_struct_or_variant(
            arm.fields.clone(),
            Some(arm.ident.clone()),
            name.clone(),
            arm.attrs.clone(),
        )?;
        probes.push(quote! {
            if #(#tests)&&* {
                #ambiguous |= #winner.replace(#index).is_some();
            }
        });
        selected.push(quote! { ::core::option::Option::Some(#index) => return #extract, });
    }
    Ok(Some(quote! {
        if #kind == stringify!(#name) && child_count == #arity {
            let mut #children = ::adze::__private::extraction::inline_children(node, &LANGUAGE);
            #(#bindings)*
            let mut #winner = ::core::option::Option::None;
            let mut #ambiguous = false;
            #(#probes)*
            if !#ambiguous {
                match #winner {
                    #(#selected)*
                    _ => {}
                }
            }
        }
    }))
}
