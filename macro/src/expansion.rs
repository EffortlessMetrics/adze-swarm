//! Grammar macro expansion from annotated Rust types to parser code.

use std::collections::{HashMap, HashSet};

use crate::errors::IteratorExt as _;
use adze_common::*;
use proc_macro2::Span;
use quote::{ToTokens, quote};
use syn::{parse::Parse, punctuated::Punctuated, *};

/// Whether generated extraction should propagate leaf conversion failures.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ExtractMode {
    Infallible,
    Fallible,
}

/// The `transform` and `try_transform` expressions declared on one leaf.
struct LeafTransforms {
    transform: Option<Expr>,
    try_transform: Option<Expr>,
}

const LEAF_PARAMETERS: [&str; 4] = ["text", "pattern", "transform", "try_transform"];

fn leaf_params(attrs: &[Attribute]) -> Result<Option<Punctuated<NameValueExpr, Token![,]>>> {
    let mut leaf_attrs = attrs
        .iter()
        .filter(|attr| attr.path() == &syn::parse_quote!(adze::leaf));
    let Some(leaf_attr) = leaf_attrs.next() else {
        return Ok(None);
    };
    if let Some(duplicate) = leaf_attrs.next() {
        return Err(syn::Error::new_spanned(
            duplicate,
            "duplicate `#[adze::leaf]` attribute; combine its parameters into one attribute",
        ));
    }
    let params =
        leaf_attr.parse_args_with(Punctuated::<NameValueExpr, Token![,]>::parse_terminated)?;
    let mut seen = HashSet::new();
    for param in &params {
        let name = param.path.to_string();
        if !LEAF_PARAMETERS.contains(&name.as_str()) {
            return Err(syn::Error::new_spanned(
                &param.path,
                format!(
                    "unknown `#[adze::leaf]` parameter `{name}`; supported parameters are `text`, `pattern`, `transform` and `try_transform`"
                ),
            ));
        }
        if !seen.insert(name.clone()) {
            return Err(syn::Error::new_spanned(
                &param.path,
                format!("duplicate `#[adze::leaf]` parameter `{name}`; specify it only once"),
            ));
        }
    }
    Ok(Some(params))
}

fn validate_leaf_attrs(contents: &[Item]) -> Result<()> {
    fn check(attrs: &[Attribute]) -> Result<()> {
        leaf_params(attrs).map(|_| ())
    }
    for item in contents {
        match item {
            Item::Enum(item_enum) => {
                check(&item_enum.attrs)?;
                for variant in &item_enum.variants {
                    // A single-field tuple variant and its field describe the same token.
                    if leaf_params(&variant.attrs)?.is_some()
                        && let Fields::Unnamed(fields) = &variant.fields
                        && fields.unnamed.len() == 1
                        && let Some(duplicate) = fields.unnamed[0]
                            .attrs
                            .iter()
                            .find(|attr| attr.path() == &syn::parse_quote!(adze::leaf))
                    {
                        return Err(syn::Error::new_spanned(
                            duplicate,
                            format!(
                                "duplicate `#[adze::leaf]` on the field of variant `{}`. \
                                 Use one attribute on either the variant or its field",
                                variant.ident
                            ),
                        ));
                    }
                    for field in &variant.fields {
                        check(&field.attrs)?;
                    }
                }
            }
            Item::Struct(item_struct) => {
                check(&item_struct.attrs)?;
                for field in &item_struct.fields {
                    check(&field.attrs)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn leaf_transforms(attrs: &[Attribute]) -> Result<LeafTransforms> {
    let leaf_params = leaf_params(attrs)?;
    let find_param = |name: &str| {
        leaf_params.as_ref().and_then(|params| {
            params
                .iter()
                .find(|param| param.path == name)
                .map(|param| param.expr.clone())
        })
    };
    let transform = find_param("transform");
    let try_transform = find_param("try_transform");
    if let (Some(_), Some(fallible)) = (&transform, &try_transform) {
        return Err(syn::Error::new_spanned(
            fallible,
            "cannot specify both `transform` and `try_transform` on the same #[adze::leaf] field",
        ));
    }
    Ok(LeafTransforms {
        transform,
        try_transform,
    })
}

/// Canonical token kind declared by a literal text or regex leaf.
fn leaf_token_kind(attrs: &[Attribute]) -> Option<String> {
    let leaf_attr = attrs
        .iter()
        .find(|attr| attr.path() == &syn::parse_quote!(adze::leaf))?;
    let params = leaf_params(std::slice::from_ref(leaf_attr)).ok()??;
    let literal_param = |name: &str| {
        params.iter().find_map(|param| {
            if param.path == name
                && let Expr::Lit(ExprLit {
                    lit: Lit::Str(value),
                    ..
                }) = &param.expr
            {
                Some(value.value())
            } else {
                None
            }
        })
    };
    literal_param("text")
        .map(|text| format!("\"{text}\""))
        .or_else(|| {
            // Regex kind spelling is supplied by the pure-Rust converter.
            // The legacy C backend retains its existing wrapper dispatch.
            if cfg!(feature = "pure-rust") {
                literal_param("pattern").map(|pattern| pattern_token_name(&pattern))
            } else {
                None
            }
        })
}

/// Only an inline alternative can be selected from the parent enum's
/// children. Named wrappers have already been dispatched by node kind.
/// Retain the legacy backend's existing fallback and spelling.
fn shape_arity(variant: &Variant) -> Option<usize> {
    if !cfg!(feature = "pure-rust") {
        return Some(variant.fields.len());
    }
    if variant_has_explicit_wrapper(&variant.attrs) {
        return None;
    }
    let count = parsed_field_count(&variant.fields);
    // A sole child plus skipped metadata is emitted in a named wrapper.
    if variant.fields.len() > 1 && count == 1 {
        return None;
    }
    Some(count)
}

fn attrs_have_try_transform(attrs: &[Attribute]) -> bool {
    // Callers run after `validate_leaf_attrs`, so a parse failure here is
    // unreachable in `expand_grammar`; keep the boolean probe total.
    leaf_params(attrs)
        .ok()
        .flatten()
        .is_some_and(|params| params.iter().any(|param| param.path == "try_transform"))
}

fn field_has_try_transform(field: &Field) -> bool {
    attrs_have_try_transform(&field.attrs)
}

fn grammar_uses_try_transform(contents: &[Item]) -> bool {
    contents.iter().any(|item| match item {
        Item::Enum(item_enum) => item_enum.variants.iter().any(|variant| {
            attrs_have_try_transform(&variant.attrs)
                || variant.fields.iter().any(field_has_try_transform)
        }),
        Item::Struct(item_struct) => {
            attrs_have_try_transform(&item_struct.attrs)
                || item_struct.fields.iter().any(field_has_try_transform)
        }
        _ => false,
    })
}

/// Whether `path` is the `adze::WithLeaf<...>` wrapper introduced by
/// `wrap_leaf_type`.
///
/// Only this adze-resolved wrapper may be rewritten to `adze::WithTryLeaf`
/// for fallible extraction. A user type that merely shares the `WithLeaf`
/// name (bare `WithLeaf`, `my_crate::WithLeaf`, ...) must keep resolving to
/// the user's own type (issue #1086).
fn is_adze_with_leaf(path: &syn::Path) -> bool {
    path.segments.len() == 2
        && path.segments[0].ident == "adze"
        && path.segments[1].ident == "WithLeaf"
}

fn rename_with_leaf_to_try(ty: &mut Type) {
    match ty {
        Type::Path(type_path) => {
            if let Some(qself) = &mut type_path.qself {
                rename_with_leaf_to_try(&mut qself.ty);
            }
            if is_adze_with_leaf(&type_path.path)
                && let Some(last) = type_path.path.segments.last_mut()
            {
                last.ident = Ident::new("WithTryLeaf", last.ident.span());
            }
            for segment in &mut type_path.path.segments {
                match &mut segment.arguments {
                    syn::PathArguments::AngleBracketed(arguments) => {
                        for argument in &mut arguments.args {
                            if let GenericArgument::Type(inner) = argument {
                                rename_with_leaf_to_try(inner);
                            }
                        }
                    }
                    syn::PathArguments::Parenthesized(arguments) => {
                        for input in &mut arguments.inputs {
                            rename_with_leaf_to_try(input);
                        }
                        if let syn::ReturnType::Type(_, output) = &mut arguments.output {
                            rename_with_leaf_to_try(output);
                        }
                    }
                    syn::PathArguments::None => {}
                }
            }
        }
        Type::Array(inner) => rename_with_leaf_to_try(&mut inner.elem),
        Type::BareFn(inner) => {
            for input in &mut inner.inputs {
                rename_with_leaf_to_try(&mut input.ty);
            }
            if let syn::ReturnType::Type(_, output) = &mut inner.output {
                rename_with_leaf_to_try(output);
            }
        }
        Type::Group(inner) => rename_with_leaf_to_try(&mut inner.elem),
        Type::Paren(inner) => rename_with_leaf_to_try(&mut inner.elem),
        Type::Ptr(inner) => rename_with_leaf_to_try(&mut inner.elem),
        Type::Reference(inner) => rename_with_leaf_to_try(&mut inner.elem),
        Type::Slice(inner) => rename_with_leaf_to_try(&mut inner.elem),
        Type::Tuple(inner) => {
            for elem in &mut inner.elems {
                rename_with_leaf_to_try(elem);
            }
        }
        _ => {}
    }
}

fn wrap_try_leaf_type(ty: &Type, skip_over: &HashSet<&str>) -> Type {
    let mut wrapped = wrap_leaf_type(ty, skip_over);
    rename_with_leaf_to_try(&mut wrapped);
    wrapped
}

fn fallible_closure_expr(closure: Expr) -> Expr {
    // Give an untyped single closure parameter the `&str` leaf-text type so
    // method calls on it (for example `text.parse::<i32>()`) type-check
    // through the generated fallible wrapper.
    let closure = match closure {
        Expr::Closure(mut closure_expr) if closure_expr.inputs.len() == 1 => {
            for input in &mut closure_expr.inputs {
                if let Pat::Ident(pat_ident) = input {
                    let pat = Pat::Ident(pat_ident.clone());
                    *input = Pat::Type(syn::PatType {
                        attrs: Vec::new(),
                        pat: Box::new(pat),
                        colon_token: Token![:](Span::call_site()),
                        ty: Box::new(syn::parse_quote!(&str)),
                    });
                }
            }
            Expr::Closure(closure_expr)
        }
        other => other,
    };
    // Bindings introduced by the macro use `mixed_site` spans, so user code
    // at the call site can neither capture nor shadow them (and vice versa):
    // user identifiers resolve as if the generated bindings were invisible,
    // while the generated uses still resolve to the generated bindings,
    // exactly like `macro_rules!` locals (issue #1086). Interpolating the
    // `Ident`s preserves their spans; the surrounding tokens keep call-site
    // spans, which is irrelevant for name resolution.
    let hygiene = Span::mixed_site();
    let text_ident = Ident::new("__adze_text", hygiene);
    let leaf_ident = Ident::new("__adze_try_leaf", hygiene);
    let error_ident = Ident::new("__adze_error", hygiene);
    // Every prelude item the generated code names is spelled by absolute path
    // so a downstream module that shadows `Result`, `Option`, `Vec`, `String`
    // (or their variants) cannot redirect this expansion.
    syn::parse_quote!(::core::option::Option::Some(&|#text_ident: &str| -> ::core::result::Result<_, ::std::string::String> {
        let #leaf_ident = #closure;
        #leaf_ident(#text_ident).map_err(|#error_ident| #error_ident.to_string())
    }))
}

fn is_sitter_attr(attr: &Attribute) -> bool {
    attr.path()
        .segments
        .iter()
        .next()
        .map(|segment| segment.ident == "adze")
        .unwrap_or(false)
}

/// Distinguishes between function parameters and struct fields during expansion.
pub enum ParamOrField {
    Param(Expr),
    Field(FieldValue),
}

impl ToTokens for ParamOrField {
    fn to_tokens(&self, tokens: &mut proc_macro2::TokenStream) {
        match self {
            ParamOrField::Param(expr) => expr.to_tokens(tokens),
            ParamOrField::Field(field) => field.to_tokens(tokens),
        }
    }
}

fn gen_field(ident_str: String, leaf: Field, mode: ExtractMode) -> Result<Expr> {
    let leaf_type = leaf.ty;
    let transforms = leaf_transforms(&leaf.attrs)?;

    let mut non_leaf = HashSet::new();
    non_leaf.insert("Spanned");
    non_leaf.insert("Box");
    non_leaf.insert("Option");
    non_leaf.insert("Vec");

    let (leaf_type, closure_expr): (Type, Expr) = match transforms {
        LeafTransforms {
            try_transform: Some(closure),
            ..
        } => (
            wrap_try_leaf_type(&leaf_type, &non_leaf),
            fallible_closure_expr(closure),
        ),
        LeafTransforms {
            transform: Some(closure),
            ..
        } => (
            wrap_leaf_type(&leaf_type, &non_leaf),
            syn::parse_quote!(::core::option::Option::Some(&#closure)),
        ),
        LeafTransforms {
            transform: None,
            try_transform: None,
        } => (leaf_type, syn::parse_quote!(::core::option::Option::None)),
    };

    Ok(match mode {
        ExtractMode::Infallible => syn::parse_quote!({
            ::adze::__private::extract_field::<#leaf_type,_>(cursor, source, last_idx, #ident_str, #closure_expr)
        }),
        ExtractMode::Fallible => syn::parse_quote!({
            ::adze::__private::extract_field_try::<#leaf_type,_>(cursor, source, last_idx, #ident_str, #closure_expr)?
        }),
    })
}

fn gen_struct_or_variant(
    fields: Fields,
    variant_ident: Option<Ident>,
    containing_type: Ident,
    container_attrs: Vec<Attribute>,
    mode: ExtractMode,
) -> Result<Expr> {
    // Special handling for single-field enum variants that might be leaf nodes
    if let (Some(variant_name), Fields::Unnamed(unnamed_fields)) = (&variant_ident, &fields)
        && unnamed_fields.unnamed.len() == 1
    {
        let field = &unnamed_fields.unnamed[0];
        // The leaf attribute may be on the field or on the variant itself
        // (e.g. `#[adze::leaf(text = "true")] Literal(bool)`); both declare
        // the variant's single token, mirroring adze-tool's grammar expansion.
        let field_is_leaf = field
            .attrs
            .iter()
            .any(|attr| attr.path() == &syn::parse_quote!(adze::leaf));
        let leaf_attr_source = if field_is_leaf {
            &field.attrs
        } else {
            &container_attrs
        };
        let is_leaf = leaf_attr_source
            .iter()
            .any(|attr| attr.path() == &syn::parse_quote!(adze::leaf));
        if is_leaf {
            // For leaf variants, extract directly from the node without navigating to children
            let leaf_type = &field.ty;
            let transforms = leaf_transforms(leaf_attr_source)?;

            let mut non_leaf = HashSet::new();
            non_leaf.insert("Spanned");
            non_leaf.insert("Box");
            non_leaf.insert("Option");
            non_leaf.insert("Vec");

            let (leaf_type, closure_expr): (Type, Expr) = match transforms {
                LeafTransforms {
                    try_transform: Some(closure),
                    ..
                } => (
                    wrap_try_leaf_type(leaf_type, &non_leaf),
                    fallible_closure_expr(closure),
                ),
                LeafTransforms {
                    transform: Some(closure),
                    ..
                } => (
                    wrap_leaf_type(leaf_type, &non_leaf),
                    syn::parse_quote!(::core::option::Option::Some(&#closure)),
                ),
                LeafTransforms {
                    transform: None,
                    try_transform: None,
                } => (
                    leaf_type.clone(),
                    syn::parse_quote!(::core::option::Option::None),
                ),
            };

            let construct_name = quote! {
                #containing_type::#variant_name
            };

            // In both modes, 'node' should be passed appropriately.
            // For tree-sitter, it's Node by value. For pure-rust, it's &ParsedNode.
            // We use 'Some(node)' because gen_struct_or_variant is called inside extract()
            // where 'node' is already un-Optioned.
            return Ok(match mode {
                ExtractMode::Infallible => syn::parse_quote!({
                    let value = <#leaf_type as ::adze::Extract<_>>::extract(::core::option::Option::Some(node), source, 0, #closure_expr);
                    #construct_name(value)
                }),
                ExtractMode::Fallible => syn::parse_quote!({
                    let value = <#leaf_type as ::adze::Extract<_>>::try_extract(::core::option::Option::Some(node), source, 0, #closure_expr)?;
                    ::core::result::Result::Ok(#construct_name(value))
                }),
            });
        }
    }

    let children_parsed = if fields == Fields::Unit {
        let expr = {
            let dummy_field = Field {
                attrs: container_attrs,
                vis: Visibility::Inherited,
                mutability: FieldMutability::None,
                ident: None,
                colon_token: None,
                ty: Type::Verbatim(quote!(())), // unit type.
            };

            gen_field("unit".to_string(), dummy_field, mode)?
        };
        vec![ParamOrField::Param(expr)]
    } else {
        // Pure Rust tuple extraction uses semantic child indices. Skipped fields
        // consume no children. Keep the original field indices for the C backend.
        let mut skipped = 0;
        fields
            .iter()
            .enumerate()
            .map(|(i, field)| {
                let expr = if let Some(skip_attrs) = field
                    .attrs
                    .iter()
                    .find(|attr| attr.path() == &syn::parse_quote!(adze::skip))
                {
                    if cfg!(feature = "pure-rust") {
                        skipped += 1;
                    }
                    skip_attrs.parse_args::<syn::Expr>()?
                } else {
                    // Named fields are looked up by their emitted label, but
                    // tuple fields are always extracted by semantic position.
                    let ident_str = match &field.ident {
                        Some(ident) if cfg!(feature = "pure-rust") => {
                            declared_field_name(&field.attrs)?.unwrap_or_else(|| ident.to_string())
                        }
                        Some(ident) => ident.to_string(),
                        None => (i - skipped).to_string(),
                    };

                    gen_field(ident_str, field.clone(), mode)?
                };

                let field = if let Some(field_name) = &field.ident {
                    ParamOrField::Field(FieldValue {
                        attrs: vec![],
                        member: Member::Named(field_name.clone()),
                        colon_token: Some(Token![:](Span::call_site())),
                        expr,
                    })
                } else {
                    ParamOrField::Param(expr)
                };
                Ok(field)
            })
            .sift::<Vec<ParamOrField>>()?
    };

    let construct_name = match variant_ident {
        Some(ident) => quote! {
            #containing_type::#ident
        },
        None => quote! {
            #containing_type
        },
    };

    let construct_expr = {
        match &fields {
            Fields::Unit => {
                let ParamOrField::Param(ref expr) = children_parsed[0] else {
                    unreachable!()
                };

                quote! {
                    {
                        #expr;
                        #construct_name
                    }
                }
            }
            Fields::Named(_) => quote! {
                #construct_name {
                    #(#children_parsed),*
                }
            },
            Fields::Unnamed(_) => quote! {
                #construct_name(
                    #(#children_parsed),*
                )
            },
        }
    };

    Ok(match mode {
        ExtractMode::Infallible => syn::parse_quote!(
            ::adze::__private::extract_struct_or_variant(node, move |cursor, last_idx| #construct_expr)
        ),
        ExtractMode::Fallible => syn::parse_quote!(
            ::adze::__private::extract_struct_or_variant_try(node, move |cursor, last_idx| ::core::result::Result::Ok(#construct_expr))
        ),
    })
}

/// Expands an annotated Rust module into grammar definitions and parser code.
pub fn expand_grammar(input: ItemMod) -> Result<ItemMod> {
    let grammar_name_str = input
        .attrs
        .iter()
        .find_map(|a| {
            if a.path() == &syn::parse_quote!(adze::grammar) {
                let grammar_name_expr = a.parse_args_with(Expr::parse).ok();
                if let Some(Expr::Lit(ExprLit {
                    attrs: _,
                    lit: Lit::Str(s),
                })) = grammar_name_expr
                {
                    Some(Ok(s.value()))
                } else {
                    Some(Err(syn::Error::new(
                        Span::call_site(),
                        "Expected a string literal grammar name",
                    )))
                }
            } else {
                None
            }
        })
        .transpose()?
        .ok_or_else(|| syn::Error::new(Span::call_site(), "Each grammar must have a name"))?;

    let (brace, new_contents) = input.content.ok_or_else(|| {
        syn::Error::new(
            Span::call_site(),
            "Expected the module to have inline contents (`mod my_module { .. }` syntax)",
        )
    })?;

    let mut language_roots: Vec<(&Ident, &Attribute)> = Vec::new();
    for item in &new_contents {
        let (ident, attrs) = match item {
            Item::Enum(ItemEnum { ident, attrs, .. })
            | Item::Struct(ItemStruct { ident, attrs, .. }) => (ident, attrs),
            _ => continue,
        };
        if let Some(language) = attrs
            .iter()
            .find(|attr| attr.path() == &syn::parse_quote!(adze::language))
        {
            language_roots.push((ident, language));
        }
    }
    let root_type = match language_roots.as_slice() {
        [] => {
            return Err(syn::Error::new(
                Span::call_site(),
                "Each parser must have the root type annotated with `#[adze::language]`",
            ));
        }
        [(ident, _)] => (*ident).clone(),
        [(first, _), (second, language), ..] => {
            return Err(syn::Error::new_spanned(
                language,
                format!(
                    "duplicate `#[adze::language]` on `{second}`; `{first}` is already the grammar root. \
                     Annotate only one type as the parse entry point"
                ),
            ));
        }
    };

    validate_leaf_attrs(&new_contents)?;
    let extraction_mode = if grammar_uses_try_transform(&new_contents) {
        ExtractMode::Fallible
    } else {
        ExtractMode::Infallible
    };

    let mut transformed: Vec<Item> = new_contents
        .iter()
        .cloned()
        .map(|c| match c {
            Item::Enum(mut e) => {
                    let enum_name = &e.ident;
                    let mut variant_arity_counts = HashMap::<usize, usize>::new();
                    for arity in e.variants.iter().filter_map(shape_arity) {
                        *variant_arity_counts.entry(arity).or_insert(0) += 1;
                    }

                    let variant_detection_logic = e.variants.iter().map(|v| {
                        let extract_expr = gen_struct_or_variant(
                            v.fields.clone(),
                            Some(v.ident.clone()),
                            e.ident.clone(),
                            v.attrs.clone(),
                            extraction_mode,
                        )?;

                        let enum_name_str = e.ident.to_string();
                        let variant_name = v.ident.to_string();
                        let expected_symbol = format!("{}_{}", enum_name_str, variant_name);

                        let detection_expr = quote! {
                            if node.kind() == #expected_symbol {
                                return #extract_expr;
                            }
                        };

                        Ok(detection_expr)
                    }).collect::<Result<Vec<_>>>()?;

                    let unique_shape_variant_detection = e.variants.iter().filter_map(|v| {
                        let arity = shape_arity(v)?;
                        let arity_is_unique = variant_arity_counts
                            .get(&arity)
                            .copied()
                            .unwrap_or_default()
                            == 1;

                        let is_leaf_variant = if let Fields::Unnamed(ref unnamed) = v.fields {
                            unnamed.unnamed.len() == 1 && (unnamed.unnamed[0]
                                .attrs
                                .iter()
                                .any(|attr| attr.path() == &syn::parse_quote!(adze::leaf))
                                || v.attrs
                                    .iter()
                                    .any(|attr| attr.path() == &syn::parse_quote!(adze::leaf)))
                        } else {
                            false
                        };

                        if !arity_is_unique || is_leaf_variant || arity == 0 {
                            return None;
                        }

                        let extract_expr = gen_struct_or_variant(
                            v.fields.clone(),
                            Some(v.ident.clone()),
                            e.ident.clone(),
                            v.attrs.clone(),
                            extraction_mode,
                        ).ok()?;

                        Some(quote! {
                            if unwrapped_node.kind() == stringify!(#enum_name) && non_extra_children.len() == #arity {
                                let node = unwrapped_node;
                                return #extract_expr;
                            }
                        })
                    }).collect::<Vec<_>>();

                    let leaf_variant_detection = e.variants.iter().filter_map(|v| {
                        // Pure-Rust wrapped variants use their named identity,
                        // never a sibling's inline token. Keep the legacy C
                        // backend's existing extraction output unchanged.
                        if cfg!(feature = "pure-rust") && variant_has_explicit_wrapper(&v.attrs) {
                            return None;
                        }
                        let leaf_attr_source = if let Fields::Unnamed(ref unnamed) = v.fields {
                            if unnamed.unnamed.len() == 1 && unnamed.unnamed[0]
                                .attrs
                                .iter()
                                .any(|attr| attr.path() == &syn::parse_quote!(adze::leaf))
                            {
                                Some(&unnamed.unnamed[0].attrs)
                            } else if unnamed.unnamed.len() == 1 {
                                Some(&v.attrs)
                            } else {
                                None
                            }
                        } else {
                            None
                        };

                        let leaf_attr_source = leaf_attr_source.filter(|attrs| {
                            attrs
                                .iter()
                                .any(|attr| attr.path() == &syn::parse_quote!(adze::leaf))
                        })?;

                        let extract_expr = gen_struct_or_variant(
                            v.fields.clone(),
                            Some(v.ident.clone()),
                            e.ident.clone(),
                            v.attrs.clone(),
                            extraction_mode,
                        ).ok()?;

                        // Dispatch from the selected native identity for both
                        // literal and regex leaves. Never replay a regex or
                        // try another variant after a selected conversion fails.
                        match leaf_token_kind(leaf_attr_source) {
                            Some(expected_kind) => {
                                Some(quote! {
                                    if unwrapped_node.kind() == #expected_kind {
                                        return #extract_expr;
                                    }
                                })
                            }
                            None => Some(quote! {
                                return #extract_expr;
                            }),
                        }
                    }).collect::<Vec<_>>();

                    e.attrs.retain(|a| !is_sitter_attr(a));
                    e.variants.iter_mut().for_each(|v| {
                        v.attrs.retain(|a| !is_sitter_attr(a));
                        v.fields.iter_mut().for_each(|f| {
                            f.attrs.retain(|a| !is_sitter_attr(a));
                        });
                    });

                    let variant_detection_logic_std = e.variants.iter().map(|v| {
                        let extract_expr = gen_struct_or_variant(
                            v.fields.clone(),
                            Some(v.ident.clone()),
                            e.ident.clone(),
                            v.attrs.clone(),
                            extraction_mode,
                        )?;

                        let enum_name_str = e.ident.to_string();
                        let variant_name = v.ident.to_string();
                        let expected_symbol = format!("{}_{}", enum_name_str, variant_name);

                        let detection_expr = quote! {
                            if child_node.kind() == #expected_symbol {
                                return #extract_expr;
                            }
                        };

                        Ok(detection_expr)
                    }).collect::<Result<Vec<_>>>()?;

                    // The tree-sitter route only gains a leaf-token block when
                    // the enum actually has single-token leaf variants.
                    let leaf_variant_detection_std =
                        if leaf_variant_detection.is_empty() {
                            quote! {}
                        } else {
                            quote! {
                                if non_extra_children.is_empty() {
                                    let node = unwrapped_node;
                                    #(#leaf_variant_detection)*
                                }
                            }
                        };

                    let fallible = extraction_mode == ExtractMode::Fallible;
                    // A `None` node reaches generated `try_extract` whenever a
                    // required child is absent (see `extract_field_try`, which
                    // forwards `None`, and `Box<T>`, which forwards its input).
                    // The fallible path reports that as a structured
                    // `MissingToken` error; the infallible `extract() -> Self`
                    // signature has no error channel, so it keeps the
                    // historical `expect` (owner decision under ADR-0008).
                    let none_arm = if fallible {
                        quote! {
                            let ::core::option::Option::Some(node) = node else {
                                return ::core::result::Result::Err(::adze::errors::ParseError {
                                    reason: ::adze::errors::ParseErrorReason::MissingToken(format!("Extract called with None node for enum {}", stringify!(#enum_name))),
                                    start: _last_idx,
                                    end: _last_idx,
                                    expected: ::std::vec::Vec::new(),
                                });
                            };
                        }
                    } else {
                        quote! {
                            let node = node.expect("Extract called with None node for enum");
                        }
                    };
                    let enum_body: proc_macro2::TokenStream = if cfg!(feature = "pure-rust") {
                        let self_call = if fallible {
                            quote!(Self::try_extract)
                        } else {
                            quote!(Self::extract)
                        };
                        let tail = if fallible {
                            quote! {
                                return ::core::result::Result::Err(::adze::errors::ParseError {
                                    reason: ::adze::errors::ParseErrorReason::UnexpectedToken(format!(
                                        "Could not determine enum variant from tree structure: node kind='{}', symbol={}, child_count={}",
                                        unwrapped_node.kind(), unwrapped_node.symbol, unwrapped_node.children.len()
                                    )),
                                    start: unwrapped_node.start_byte,
                                    end: unwrapped_node.end_byte,
                                    expected: ::std::vec::Vec::new(),
                                });
                            }
                        } else {
                            quote! {
                                panic!("Could not determine enum variant from tree structure: node kind='{}', symbol={}, child_count={}",
                                    unwrapped_node.kind(), unwrapped_node.symbol, unwrapped_node.children.len())
                            }
                        };
                        quote! {
                            #none_arm

                            fn unwrap_hidden_rules<'a>(node: &'a ::adze::pure_parser::ParsedNode) -> &'a ::adze::pure_parser::ParsedNode {
                                let non_extra_children: ::std::vec::Vec<_> = node.children.iter().filter(|c| !c.is_extra).collect();
                                if (node.kind() == "source_file" || node.kind().starts_with('_')) && !non_extra_children.is_empty() {
                                    return unwrap_hidden_rules(non_extra_children[0]);
                                }
                                node
                            }

                            let unwrapped_node = unwrap_hidden_rules(node);

                            // Check if this is an enum wrapper node, ignoring extras
                            let non_extra_children: ::std::vec::Vec<_> = unwrapped_node.children.iter().filter(|c| !c.is_extra).collect();
                            if unwrapped_node.kind() == stringify!(#enum_name) && non_extra_children.len() == 1 {
                                let child_node = non_extra_children[0];
                                return #self_call(::core::option::Option::Some(child_node), source, _last_idx, _leaf_fn);
                            }

                            let node = unwrapped_node;
                            #(#variant_detection_logic)*
                            #(#unique_shape_variant_detection)*

                            if non_extra_children.is_empty() {
                                let node = unwrapped_node;
                                #(#leaf_variant_detection)*
                            }

                            #tail
                        }
                    } else {
                        let self_call = if fallible {
                            quote!(Self::try_extract)
                        } else {
                            quote!(Self::extract)
                        };
                        let tail = if fallible {
                            quote! {
                                return ::core::result::Result::Err(::adze::errors::ParseError {
                                    reason: ::adze::errors::ParseErrorReason::UnexpectedToken(format!(
                                        "Could not determine enum variant from tree structure: node kind='{}', child_count={}",
                                        unwrapped_node.kind(), unwrapped_node.child_count()
                                    )),
                                    start: unwrapped_node.start_byte(),
                                    end: unwrapped_node.end_byte(),
                                    expected: ::std::vec::Vec::new(),
                                });
                            }
                        } else {
                            quote! {
                                panic!("Could not determine enum variant from tree structure: node kind='{}', child_count={}",
                                    unwrapped_node.kind(), unwrapped_node.child_count())
                            }
                        };
                        quote! {
                            #none_arm

                            fn unwrap_hidden_rules(node: ::adze::tree_sitter::Node) -> ::adze::tree_sitter::Node {
                                let mut cursor = node.walk();
                                let non_extra_children: ::std::vec::Vec<_> = node.children(&mut cursor).filter(|c| !c.is_extra()).collect();
                                if (node.kind() == "source_file" || node.kind().starts_with('_')) && !non_extra_children.is_empty() {
                                    if let ::core::option::Option::Some(child) = non_extra_children.first() {
                                        return unwrap_hidden_rules(*child);
                                    }
                                }
                                node
                            }

                            let unwrapped_node = unwrap_hidden_rules(node);

                            // Check if this is an enum wrapper node, ignoring extras
                            let mut cursor = unwrapped_node.walk();
                            let non_extra_children: ::std::vec::Vec<_> = unwrapped_node.children(&mut cursor).filter(|c| !c.is_extra()).collect();
                            if unwrapped_node.kind() == stringify!(#enum_name) && non_extra_children.len() == 1 {
                                let child = non_extra_children[0];
                                return #self_call(::core::option::Option::Some(child), source, _last_idx, _leaf_fn);
                            }

                            let child_node = unwrapped_node;
                            #(#variant_detection_logic_std)*

                            #leaf_variant_detection_std

                            #tail
                        }
                    };

                    let extract_impl: Item = match (cfg!(feature = "pure-rust"), fallible) {
                        (true, true) => syn::parse_quote! {
                            impl ::adze::Extract<#enum_name> for #enum_name {
                                type LeafFn = ();
                                const GRAMMAR_NAME: &'static str = #grammar_name_str;

                                fn extract(node: ::core::option::Option<&::adze::pure_parser::ParsedNode>, source: &[u8], _last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> Self {
                                    Self::try_extract(node, source, _last_idx, _leaf_fn)
                                        .unwrap_or_else(|error| panic!("leaf conversion failed: {error}"))
                                }

                                fn try_extract(node: ::core::option::Option<&::adze::pure_parser::ParsedNode>, source: &[u8], _last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> ::core::result::Result<Self, ::adze::errors::ParseError> {
                                    #enum_body
                                }
                            }
                        },
                        (true, false) => syn::parse_quote! {
                            impl ::adze::Extract<#enum_name> for #enum_name {
                                type LeafFn = ();
                                const GRAMMAR_NAME: &'static str = #grammar_name_str;

                                fn extract(node: ::core::option::Option<&::adze::pure_parser::ParsedNode>, source: &[u8], _last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> Self {
                                    #enum_body
                                }
                            }
                        },
                        (false, true) => syn::parse_quote! {
                            impl ::adze::Extract<#enum_name> for #enum_name {
                                type LeafFn = ();

                                fn extract(node: ::core::option::Option<::adze::tree_sitter::Node>, source: &[u8], _last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> Self {
                                    Self::try_extract(node, source, _last_idx, _leaf_fn)
                                        .unwrap_or_else(|error| panic!("leaf conversion failed: {error}"))
                                }

                                fn try_extract(node: ::core::option::Option<::adze::tree_sitter::Node>, source: &[u8], _last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> ::core::result::Result<Self, ::adze::errors::ParseError> {
                                    #enum_body
                                }
                            }
                        },
                        (false, false) => syn::parse_quote! {
                            impl ::adze::Extract<#enum_name> for #enum_name {
                                type LeafFn = ();

                                fn extract(node: ::core::option::Option<::adze::tree_sitter::Node>, source: &[u8], _last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> Self {
                                    #enum_body
                                }
                            }
                        },
                    };
                    Ok(vec![Item::Enum(e), extract_impl])
            }

            Item::Struct(mut s) => {
                    let struct_name = &s.ident;
                    let extract_expr = gen_struct_or_variant(
                        s.fields.clone(),
                        None,
                        s.ident.clone(),
                        s.attrs.clone(),
                        extraction_mode,
                    )?;

                    s.attrs.retain(|a| !is_sitter_attr(a));
                    s.fields.iter_mut().for_each(|f| {
                        f.attrs.retain(|a| !is_sitter_attr(a));
                    });

                    let extract_impl: Item = match (
                        cfg!(feature = "pure-rust"),
                        extraction_mode == ExtractMode::Fallible,
                    ) {
                        (true, true) => syn::parse_quote! {
                            impl ::adze::Extract<#struct_name> for #struct_name {
                                type LeafFn = ();
                                const GRAMMAR_NAME: &'static str = #grammar_name_str;

                                fn extract(node: ::core::option::Option<&::adze::pure_parser::ParsedNode>, source: &[u8], last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> Self {
                                    Self::try_extract(node, source, last_idx, _leaf_fn)
                                        .unwrap_or_else(|error| panic!("leaf conversion failed: {error}"))
                                }

                                fn try_extract(node: ::core::option::Option<&::adze::pure_parser::ParsedNode>, source: &[u8], last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> ::core::result::Result<Self, ::adze::errors::ParseError> {
                                    let ::core::option::Option::Some(node) = node else {
                                        return ::core::result::Result::Err(::adze::errors::ParseError {
                                            reason: ::adze::errors::ParseErrorReason::MissingToken(format!("Extract called with None node for struct {}", stringify!(#struct_name))),
                                            start: last_idx,
                                            end: last_idx,
                                            expected: ::std::vec::Vec::new(),
                                        });
                                    };
                                    #extract_expr
                                }
                            }
                        },
                        (true, false) => syn::parse_quote! {
                            impl ::adze::Extract<#struct_name> for #struct_name {
                                type LeafFn = ();
                                const GRAMMAR_NAME: &'static str = #grammar_name_str;

                                fn extract(node: ::core::option::Option<&::adze::pure_parser::ParsedNode>, source: &[u8], last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> Self {
                                    let node = node.expect("Extract called with None node for struct");
                                    #extract_expr
                                }
                            }
                        },
                        (false, true) => syn::parse_quote! {
                            impl ::adze::Extract<#struct_name> for #struct_name {
                                type LeafFn = ();

                                fn extract(node: ::core::option::Option<::adze::tree_sitter::Node>, source: &[u8], last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> Self {
                                    Self::try_extract(node, source, last_idx, _leaf_fn)
                                        .unwrap_or_else(|error| panic!("leaf conversion failed: {error}"))
                                }

                                fn try_extract(node: ::core::option::Option<::adze::tree_sitter::Node>, source: &[u8], last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> ::core::result::Result<Self, ::adze::errors::ParseError> {
                                    let ::core::option::Option::Some(node) = node else {
                                        return ::core::result::Result::Err(::adze::errors::ParseError {
                                            reason: ::adze::errors::ParseErrorReason::MissingToken(format!("Extract called with None node for struct {}", stringify!(#struct_name))),
                                            start: last_idx,
                                            end: last_idx,
                                            expected: ::std::vec::Vec::new(),
                                        });
                                    };
                                    #extract_expr
                                }
                            }
                        },
                        (false, false) => syn::parse_quote! {
                            impl ::adze::Extract<#struct_name> for #struct_name {
                                type LeafFn = ();

                                fn extract(node: ::core::option::Option<::adze::tree_sitter::Node>, source: &[u8], last_idx: usize, _leaf_fn: ::core::option::Option<&Self::LeafFn>) -> Self {
                                    let node = node.expect("Extract called with None node for struct");
                                    #extract_expr
                                }
                            }
                        },
                    };

                    Ok(vec![Item::Struct(s), extract_impl])
            }

            o => Ok(vec![o]),
        })
        .sift::<Vec<_>>()?.into_iter().flatten().collect();

    let tree_sitter_ident = Ident::new(
        &format!("tree_sitter_{grammar_name_str}"),
        Span::call_site(),
    );

    if cfg!(feature = "pure-rust") {
        transformed.push(syn::parse_quote! {
            include!(concat!(env!("OUT_DIR"), "/grammar_", #grammar_name_str, "/parser_", #grammar_name_str, ".rs"));
        });

        transformed.push(syn::parse_quote! {
            pub fn language() -> &'static ::adze::pure_parser::TSLanguage {
                &LANGUAGE
            }
        });

        transformed.push(syn::parse_quote! {
            pub const LANGUAGE_REF: &'static ::adze::pure_parser::TSLanguage = &LANGUAGE;
        });

        let root_type_docstr = format!("[`{root_type}`]");
        transformed.push(syn::parse_quote! {
            /// Parse an input string according to the grammar. Returns either any parsing errors that happened, or a
            #[doc = #root_type_docstr]
            /// instance containing the parsed structured data.
            pub fn parse(input: &str) -> ::core::result::Result<#root_type, ::std::vec::Vec<::adze::errors::ParseError>> {
                ::adze::__private::parse_with_identity::<#root_type>(input, language(), ::core::option::Option::Some(&START_IDENTITY))
            }
        });
    } else {
        transformed.push(syn::parse_quote! {
            unsafe extern "C" {
                fn #tree_sitter_ident() -> ::adze::tree_sitter::Language;
            }
        });

        transformed.push(syn::parse_quote! {
            pub fn language() -> ::adze::tree_sitter::Language {
                unsafe { #tree_sitter_ident() }
            }
        });

        let root_type_docstr = format!("[`{root_type}`]");
        transformed.push(syn::parse_quote! {
            /// Parse an input string according to the grammar. Returns either any parsing errors that happened, or a
            #[doc = #root_type_docstr]
            /// instance containing the parsed structured data.
            pub fn parse(input: &str) -> ::core::result::Result<#root_type, ::std::vec::Vec<::adze::errors::ParseError>> {
                ::adze::__private::parse::<#root_type>(input, language)
            }
        });
    }

    let mut filtered_attrs = input.attrs;
    filtered_attrs.retain(|a| !is_sitter_attr(a));
    Ok(ItemMod {
        attrs: filtered_attrs,
        vis: input.vis,
        unsafety: None,
        mod_token: input.mod_token,
        ident: input.ident,
        content: Some((brace, transformed)),
        semi: input.semi,
    })
}

#[cfg(test)]
mod name_hygiene_1086_tests {
    use super::*;

    fn parse_ty(source: &str) -> Type {
        syn::parse_str(source).expect("test type must parse")
    }

    /// Render through the same `TokenStream` display as the assertions, so
    /// whitespace differences in the input never matter.
    fn ty_string(ty: &Type) -> String {
        ty.to_token_stream().to_string()
    }

    fn renamed(source: &str) -> String {
        let mut ty = parse_ty(source);
        rename_with_leaf_to_try(&mut ty);
        ty_string(&ty)
    }

    fn assert_renamed_to(input: &str, expected: &str) {
        assert_eq!(
            renamed(input),
            ty_string(&parse_ty(expected)),
            "rename of `{input}`"
        );
    }

    fn assert_renamed_unchanged(source: &str) {
        assert_renamed_to(source, source);
    }

    #[test]
    fn try_rename_rewrites_adze_resolved_with_leaf() {
        assert_renamed_to("adze::WithLeaf<String>", "adze::WithTryLeaf<String>");
        assert_renamed_to(
            "Vec<adze::WithLeaf<String>>",
            "Vec<adze::WithTryLeaf<String>>",
        );
        assert_renamed_to(
            "adze::WithLeaf<adze::WithLeaf<String>>",
            "adze::WithTryLeaf<adze::WithTryLeaf<String>>",
        );
        // Leading-colon spelling of the same adze wrapper is still adze's.
        assert_renamed_to("::adze::WithLeaf<String>", "::adze::WithTryLeaf<String>");
    }

    #[test]
    fn try_rename_leaves_user_with_leaf_types_untouched() {
        // Bare user type sharing the name.
        assert_renamed_unchanged("WithLeaf<String>");
        // Qualified user types sharing the name.
        assert_renamed_unchanged("my_crate::WithLeaf<String>");
        assert_renamed_unchanged("crate::WithLeaf<String>");
        // Nested inside other containers and compound types.
        assert_renamed_unchanged("Option<WithLeaf<String>>");
        assert_renamed_unchanged("Vec<my::WithLeaf<u32>>");
        assert_renamed_unchanged("Result<WithLeaf<A>, WithLeaf<B>>");
        assert_renamed_unchanged("fn(WithLeaf<String>) -> bool");
        assert_renamed_unchanged("&[WithLeaf<u8>]");
        // Mixed: only the adze-resolved wrapper is rewritten.
        assert_renamed_to(
            "Wrapper<adze::WithLeaf<A>, other::WithLeaf<B>>",
            "Wrapper<adze::WithTryLeaf<A>, other::WithLeaf<B>>",
        );
    }

    #[test]
    fn shape_arity_distinguishes_node_children_from_rust_fields() {
        let inline: syn::Variant = syn::parse_quote! { Pair(u8, #[adze::skip(0)] u8, u8) };
        let wrapper: syn::Variant = syn::parse_quote! { #[adze::no_inline] Named(u8, u8) };
        let single: syn::Variant = syn::parse_quote! { Tag(#[adze::skip(0)] u8, u8) };
        if cfg!(feature = "pure-rust") {
            assert_eq!(super::shape_arity(&single), None);
            assert_eq!(super::shape_arity(&inline), Some(2));
            assert_eq!(super::shape_arity(&wrapper), None);
        } else {
            assert_eq!(super::shape_arity(&single), Some(2));
            assert_eq!(super::shape_arity(&inline), Some(3));
            assert_eq!(super::shape_arity(&wrapper), Some(2));
        }
    }

    fn skip_over_for_fields() -> HashSet<&'static str> {
        ["Spanned", "Box", "Option", "Vec"].into_iter().collect()
    }

    #[test]
    fn wrap_try_leaf_type_scopes_rename_to_adze_wrapper() {
        let skip_over = skip_over_for_fields();
        let wrapped = |source: &str| ty_string(&wrap_try_leaf_type(&parse_ty(source), &skip_over));
        let expected = |source: &str| ty_string(&parse_ty(source));

        assert_eq!(
            wrapped("my::WithLeaf<String>"),
            expected("adze::WithTryLeaf<my::WithLeaf<String>>"),
        );
        assert_eq!(
            wrapped("WithLeaf<String>"),
            expected("adze::WithTryLeaf<WithLeaf<String>>"),
        );
        assert_eq!(
            wrapped("Vec<String>"),
            expected("Vec<adze::WithTryLeaf<String>>"),
        );
        assert_eq!(wrapped("String"), expected("adze::WithTryLeaf<String>"),);
    }

    #[test]
    fn grammar_expansion_preserves_colliding_user_with_leaf() {
        let expanded = expand_grammar(syn::parse_quote! {
            #[adze::grammar("hygiene_test")]
            mod grammar {
                #[adze::language]
                pub struct Root {
                    #[adze::leaf(pattern = r"\d+", try_transform = |v: &str| v.parse::<i32>())]
                    value: my_crate::WithLeaf<i32>,
                }
            }
        })
        .expect("grammar with user WithLeaf must expand");
        let text = expanded.to_token_stream().to_string();
        assert!(
            text.contains("adze :: WithTryLeaf < my_crate :: WithLeaf"),
            "fixed expansion wraps the user type instead of rewriting it: {text}"
        );
        assert!(
            !text.contains("my_crate :: WithTryLeaf"),
            "user path must survive the fallible rewrite: {text}"
        );
    }

    #[test]
    fn fallible_closure_keeps_stable_binding_names() {
        let closure: Expr = syn::parse_quote!(|v| v.parse::<i32>());
        let text = fallible_closure_expr(closure).to_token_stream().to_string();
        for binding in ["__adze_text", "__adze_try_leaf", "__adze_error"] {
            assert!(
                text.contains(binding),
                "generated wrapper must keep the `{binding}` binding name: {text}"
            );
        }
    }

    #[test]
    fn fallible_closure_preserves_adversarial_user_bindings() {
        // The user closure itself shadows every generated binding name; the
        // macro must carry it through verbatim and still emit exactly one
        // generated wrapper around it.
        let closure: Expr = syn::parse_quote!(|__adze_text| __adze_text.parse::<i32>());
        let text = fallible_closure_expr(closure).to_token_stream().to_string();
        // Generated parameter plus generated call argument, plus the user's
        // own parameter and body use.
        let uses = text.matches("__adze_text").count();
        assert_eq!(
            uses, 4,
            "user `__adze_text` must survive alongside the generated one: {text}"
        );
        assert_eq!(
            text.matches("__adze_try_leaf").count(),
            2,
            "exactly one generated `let` binding and its use: {text}"
        );
        assert!(
            text.contains("__adze_error"),
            "generated error mapping must survive adversarial input: {text}"
        );
    }
}

#[cfg(test)]
mod none_node_error_tests {
    use super::*;

    fn expanded_text(grammar: ItemMod) -> String {
        expand_grammar(grammar)
            .expect("test grammar must expand")
            .to_token_stream()
            .to_string()
    }

    fn fallible_struct_text() -> String {
        expanded_text(syn::parse_quote! {
            #[adze::grammar("none_struct_test")]
            mod grammar {
                #[adze::language]
                pub struct Root {
                    #[adze::leaf(pattern = r"\d+", try_transform = |v: &str| v.parse::<i32>())]
                    value: i32,
                }
            }
        })
    }

    fn fallible_enum_text() -> String {
        expanded_text(syn::parse_quote! {
            #[adze::grammar("none_enum_test")]
            mod grammar {
                #[adze::language]
                pub enum Root {
                    Count(#[adze::leaf(pattern = r"\d+", try_transform = |v: &str| v.parse::<i32>())] i32),
                    Flag(bool),
                }
            }
        })
    }

    fn infallible_struct_text() -> String {
        expanded_text(syn::parse_quote! {
            #[adze::grammar("none_infallible_struct_test")]
            mod grammar {
                #[adze::language]
                pub struct Root {
                    #[adze::leaf(pattern = r"\d+")]
                    value: String,
                }
            }
        })
    }

    fn infallible_enum_text() -> String {
        expanded_text(syn::parse_quote! {
            #[adze::grammar("none_infallible_enum_test")]
            mod grammar {
                #[adze::language]
                pub enum Root {
                    #[adze::leaf(text = "true")]
                    Yes(bool),
                    #[adze::leaf(text = "false")]
                    No(bool),
                }
            }
        })
    }

    #[test]
    fn test_fallible_struct_none_node_returns_missing_token() {
        let text = fallible_struct_text();
        assert!(
            text.contains("try_extract"),
            "fallible grammar must emit a try_extract path: {text}"
        );
        assert!(
            text.contains("MissingToken"),
            "None node must surface as a structured MissingToken error, not a panic: {text}"
        );
        assert!(
            !text.contains("expect ("),
            "fallible try_extract must not unwrap the node option: {text}"
        );
    }

    #[test]
    fn test_fallible_enum_none_node_returns_missing_token() {
        let text = fallible_enum_text();
        assert!(
            text.contains("try_extract"),
            "fallible grammar must emit a try_extract path: {text}"
        );
        assert!(
            text.contains("MissingToken"),
            "None node must surface as a structured MissingToken error, not a panic: {text}"
        );
        assert!(
            !text.contains("expect ("),
            "fallible try_extract must not unwrap the node option: {text}"
        );
    }

    #[test]
    fn test_infallible_struct_keeps_expect_without_error_channel() {
        // `extract() -> Self` cannot return `ParseError`; changing that is a
        // trait-signature decision owned under ADR-0008, so the infallible
        // path keeps its historical `expect` until that decision lands.
        let text = infallible_struct_text();
        assert!(
            !text.contains("try_extract"),
            "infallible grammar must not emit a fallible path: {text}"
        );
        assert!(
            text.contains("Extract called with None node for struct"),
            "infallible struct keeps the documented expect boundary: {text}"
        );
    }

    #[test]
    fn test_infallible_enum_keeps_expect_without_error_channel() {
        let text = infallible_enum_text();
        assert!(
            !text.contains("try_extract"),
            "infallible grammar must not emit a fallible path: {text}"
        );
        assert!(
            text.contains("Extract called with None node for enum"),
            "infallible enum keeps the documented expect boundary: {text}"
        );
    }
}

#[cfg(test)]
mod prelude_hygiene_tests {
    //! Generated tokens must name prelude items by absolute path (#1072
    //! follow-up). A downstream crate may legally put its own `Result` alias,
    //! `Option`, `Vec`, `String` or variant constructor in scope; every
    //! generated use must still resolve the real prelude item.
    use super::*;

    /// Prelude names the generated code depends on. None may appear in the
    /// expansion unless a `::` path qualifier precedes it. User code in these
    /// fixtures avoids all of them, so any unqualified occurrence is generated.
    const PRELUDE_NAMES: [&str; 8] = [
        "Option", "Result", "String", "Vec", "Ok", "Err", "Some", "None",
    ];

    fn expanded_tokens(grammar: ItemMod) -> proc_macro2::TokenStream {
        expand_grammar(grammar)
            .expect("test grammar must expand")
            .to_token_stream()
    }

    /// Spellings of prelude names that are *not* preceded by a `::` path
    /// qualifier. `prev`/`prev_prev` carry the two preceding token spellings;
    /// `::Result` yields `":" ":"` while `field: Result` yields one `:`.
    fn bare_prelude_names(tokens: proc_macro2::TokenStream) -> Vec<String> {
        fn walk(
            tokens: proc_macro2::TokenStream,
            prev_prev: &mut String,
            prev: &mut String,
            found: &mut Vec<String>,
        ) {
            for token in tokens {
                match token {
                    proc_macro2::TokenTree::Group(group) => {
                        walk(group.stream(), prev_prev, prev, found);
                        // A group is not a path qualifier: the token after it
                        // can never inherit the group's last inner token.
                        *prev_prev = String::new();
                        *prev = String::new();
                    }
                    proc_macro2::TokenTree::Ident(ident) => {
                        let name = ident.to_string();
                        let qualified = prev.as_str() == ":" && prev_prev.as_str() == ":";
                        if !qualified && PRELUDE_NAMES.contains(&name.as_str()) {
                            found.push(name.clone());
                        }
                        *prev_prev = std::mem::take(prev);
                        *prev = name;
                    }
                    other => {
                        let spelling = other.to_string();
                        *prev_prev = std::mem::take(prev);
                        *prev = spelling;
                    }
                }
            }
        }

        let mut found = Vec::new();
        let mut prev = String::new();
        let mut prev_prev = String::new();
        walk(tokens, &mut prev_prev, &mut prev, &mut found);
        found.sort();
        found.dedup();
        found
    }

    fn fallible_enum_tokens() -> proc_macro2::TokenStream {
        expanded_tokens(syn::parse_quote! {
            #[adze::grammar("prelude_hygiene_enum")]
            mod grammar {
                #[adze::language]
                pub enum Root {
                    Count(#[adze::leaf(pattern = r"\d+", try_transform = |v: &str| v.parse::<i32>())] i32),
                    Flag(bool),
                }
            }
        })
    }

    fn fallible_struct_tokens() -> proc_macro2::TokenStream {
        expanded_tokens(syn::parse_quote! {
            #[adze::grammar("prelude_hygiene_struct")]
            mod grammar {
                #[adze::language]
                pub struct Root {
                    #[adze::leaf(pattern = r"\d+", try_transform = |v: &str| v.parse::<i32>())]
                    value: i32,
                }
            }
        })
    }

    #[test]
    fn test_fallible_enum_emits_only_qualified_prelude_names() {
        let tokens = fallible_enum_tokens();
        let bare = bare_prelude_names(tokens.clone());
        assert!(
            bare.is_empty(),
            "generated enum code must qualify prelude items, found {bare:?} in: {tokens}"
        );
    }

    #[test]
    fn test_fallible_struct_emits_only_qualified_prelude_names() {
        let tokens = fallible_struct_tokens();
        let bare = bare_prelude_names(tokens.clone());
        assert!(
            bare.is_empty(),
            "generated struct code must qualify prelude items, found {bare:?} in: {tokens}"
        );
    }

    #[test]
    fn test_emitted_paths_name_core_and_std_explicitly() {
        let text = fallible_enum_tokens().to_string();
        for expected in [
            ":: core :: option :: Option",
            ":: core :: result :: Result",
            ":: std :: vec :: Vec",
        ] {
            assert!(
                text.contains(expected),
                "generated text must name `{expected}`: {text}"
            );
        }
    }
}
