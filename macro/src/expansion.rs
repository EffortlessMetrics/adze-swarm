//! Grammar macro expansion from annotated Rust types to parser code.

use std::collections::{HashMap, HashSet};

use crate::errors::IteratorExt as _;
use adze_common::*;
use proc_macro2::Span;
use quote::{ToTokens, quote};
use syn::{parse::Parse, punctuated::Punctuated, *};

// The diagnostic integration tests import this file by path.
#[path = "expansion/alternatives.rs"]
mod alternatives;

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
fn leaf_token_kind(attrs: &[Attribute], named_rule: bool) -> Option<String> {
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
    // Native lowering chooses a literal pattern parameter before text,
    // independent of attribute order. Use the same token for extraction.
    if cfg!(feature = "pure-rust")
        && let Some(pattern) = literal_param("pattern")
    {
        return Some(if named_rule {
            hidden_pattern_token_name(&pattern)
        } else {
            pattern_token_name(&pattern)
        });
    }
    literal_param("text").map(|text| {
        if named_rule || !cfg!(feature = "pure-rust") {
            text
        } else {
            format!("\"{text}\"")
        }
    })
}

/// A single inlined field can be a token or a list, even if the list
/// elements themselves have a leaf transform.
fn single_named_field(fields: &Fields) -> Option<&Field> {
    let Fields::Named(named) = fields else {
        return None;
    };
    let field = named.named.first()?;
    (cfg!(feature = "pure-rust") && named.named.len() == 1 && !is_skipped_field(field))
        .then_some(field)
}

fn vector_field(field: &Field) -> bool {
    try_extract_inner_type(&field.ty, "Vec", &HashSet::from(["Spanned", "Box"])).1
}

/// A field that may be absent or repeated. The generator never lowers its
/// short token to a bare operator, so it always keeps a field label.
fn variable_field(field: &Field) -> bool {
    vector_field(field)
        || try_extract_inner_type(&field.ty, "Option", &HashSet::from(["Spanned", "Box"])).1
}

fn named_leaf(fields: &Fields) -> Option<&Field> {
    let field = single_named_field(fields)?;
    (!vector_field(field)
        && field
            .attrs
            .iter()
            .any(|a| a.path() == &syn::parse_quote!(adze::leaf)))
    .then_some(field)
}

fn named_label(field: &Field) -> Option<String> {
    declared_field_name(&field.attrs)
        .ok()?
        .or_else(|| field.ident.as_ref().map(Ident::to_string))
}

// A raw literal can spell the diagnostic name of a regex or the quoted
// spelling of another literal. Only equal literals are interned across
// inline and declared forms. Keep the matcher category through dispatch.
#[derive(Clone, PartialEq, Eq, Hash)]
enum NativeTerminal {
    Literal(String),
    HiddenPattern(String),
    InlinePattern(String),
}

impl NativeTerminal {
    fn from_leaf(attrs: &[Attribute], inline: bool) -> Option<Self> {
        let pattern = leaf_params(attrs)
            .ok()??
            .iter()
            .any(|p| p.path == "pattern");
        let kind = leaf_token_kind(attrs, !inline || !pattern)?;
        Some(match (pattern, inline) {
            (false, _) => Self::Literal(kind),
            (true, false) => Self::HiddenPattern(kind),
            (true, true) => Self::InlinePattern(kind),
        })
    }

    fn spelling(&self) -> &str {
        match self {
            Self::Literal(kind) | Self::HiddenPattern(kind) | Self::InlinePattern(kind) => kind,
        }
    }

    fn matches(&self, kind: &Ident, tuple: bool) -> proc_macro2::TokenStream {
        match self {
            Self::InlinePattern(name) => quote! { node.is_named() && #kind == #name },
            Self::HiddenPattern(name) => quote! { !node.is_named() && #kind == #name },
            Self::Literal(text) => {
                let quoted = tuple.then(|| {
                    let spelling = format!("\"{text}\"");
                    quote! { || #kind == #spelling }
                });
                quote! {
                    !node.is_named() && (#kind == #text #quoted)
                    && source.get(node.start_byte..node.end_byte) == ::core::option::Option::Some(#text.as_bytes())
                }
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct FieldBinding {
    label: String,
    token: NativeTerminal,
}

impl FieldBinding {
    fn declared(variant: &Variant) -> Option<Self> {
        if variant_has_explicit_wrapper(&variant.attrs) {
            return None;
        }
        let field = named_leaf(&variant.fields)?;
        Some(Self {
            label: named_label(field)?,
            token: NativeTerminal::from_leaf(&field.attrs, false)?,
        })
    }

    fn tuple(variant: &Variant) -> Option<Self> {
        if !cfg!(feature = "pure-rust") || variant_has_explicit_wrapper(&variant.attrs) {
            return None;
        }
        let Fields::Unnamed(tuple) = &variant.fields else {
            return None;
        };
        let field = tuple.unnamed.first()?;
        if tuple.unnamed.len() != 1 || is_skipped_field(field) {
            return None;
        }
        let label = declared_field_name(&field.attrs).ok()??;
        let attrs = if leaf_params(&field.attrs).ok()?.is_some() {
            &field.attrs
        } else {
            &variant.attrs
        };
        Some(Self {
            label,
            token: NativeTerminal::from_leaf(attrs, true)?,
        })
    }

    // Hidden regexes and interned literals can have identical names and
    // namedness. In that case even the same source bytes can match both.
    // Honor the column chosen by the generated lexer, in either arm order.
    fn column_test(&self, bindings: &HashMap<Self, usize>) -> Option<proc_macro2::TokenStream> {
        let (other, test) = match &self.token {
            NativeTerminal::HiddenPattern(name) => {
                (NativeTerminal::Literal(name.clone()), quote! { .is_ok() })
            }
            NativeTerminal::Literal(text) if text.starts_with("_/") => (
                NativeTerminal::HiddenPattern(text.clone()),
                quote! { .is_err() },
            ),
            _ => return None,
        };
        bindings.contains_key(&Self { label: self.label.clone(), token: other }).then(|| quote! {
            && __ADZE_PATTERN_COLUMNS.binary_search(&::core::primitive::usize::from(node.symbol)) #test
        })
    }

    // A shared token cannot stand in for a unique wrapper. An actual
    // ambiguity must also stop later kind-only and arity guesses.
    fn selection(
        &self,
        kind: &Ident,
        direct: &Expr,
        bindings: &HashMap<Self, usize>,
        wrapper: Option<(&str, bool)>,
    ) -> proc_macro2::TokenStream {
        let label = &self.label;
        let select = |unique| {
            if unique {
                quote! { return #direct; }
            } else {
                quote! {
                    return ::core::result::Result::Err(::adze::errors::ParseError {
                        reason: ::adze::errors::ParseErrorReason::UnexpectedToken(
                            ::std::format!("Could not determine enum variant for shared field '{}'", #label)
                        ),
                        start: node.start_byte,
                        end: node.end_byte,
                        expected: ::std::vec::Vec::new(),
                    });
                }
            }
        };
        let inline = select(bindings.get(self) == Some(&1));
        let column = self.column_test(bindings);
        let matches = self.token.matches(kind, wrapper.is_none());
        let wrapped = wrapper.map(|(name, unique)| {
            let token = self.token.spelling();
            let child = Ident::new("__adze_child", Span::mixed_site());
            let selected = select(unique);
            quote! {
                if #kind == #name && child_count == 1 {
                    if let ::core::option::Option::Some(node) = node.children.iter()
                        .find(|#child| !#child.is_extra)
                        .filter(|#child| #child.kind() == #token)
                    {
                        #selected
                    }
                }
            }
        });
        quote! {
            if node.field_name() == ::core::option::Option::Some(#label) {
                if child_count == 0 && #matches #column {
                    #inline
                }
                #wrapped
            }
        }
    }
}

// The literal an unlabelled one-slot arm declares, on its field or on itself.
fn tuple_literal(variant: &Variant) -> Option<NativeTerminal> {
    let Fields::Unnamed(tuple) = &variant.fields else {
        return None;
    };
    let field = tuple.unnamed.first()?;
    if tuple.unnamed.len() != 1 || variant_has_explicit_wrapper(&variant.attrs) {
        return None;
    }
    let is_leaf = |attr: &Attribute| attr.path() == &syn::parse_quote!(adze::leaf);
    let attrs = if field.attrs.iter().any(is_leaf) {
        &field.attrs
    } else {
        &variant.attrs
    };
    NativeTerminal::from_leaf(attrs, true)
        .filter(|terminal| matches!(terminal, NativeTerminal::Literal(_)))
}

// A reference to a lexical tuple struct can lower to the same single
// token as a direct leaf. The converter belongs to the referenced type.
fn lexical_newtype(item: &Item) -> Option<(String, NativeTerminal)> {
    let Item::Struct(item) = item else {
        return None;
    };
    let Fields::Unnamed(fields) = &item.fields else {
        return None;
    };
    let field = fields.unnamed.first()?;
    if fields.unnamed.len() != 1 || is_skipped_field(field) || vector_field(field) {
        return None;
    }
    let kind = NativeTerminal::from_leaf(&field.attrs, false)
        .or_else(|| NativeTerminal::from_leaf(&item.attrs, false))?;
    Some((item.ident.to_string(), kind))
}

struct LexicalReference<'a> {
    field: &'a Field,
    attrs: &'a [Attribute],
    binding: FieldBinding,
    name: String,
}

impl<'a> LexicalReference<'a> {
    fn for_variant(
        variant: &'a Variant,
        owner: &Ident,
        lexical: &HashMap<String, NativeTerminal>,
    ) -> Option<Self> {
        if !cfg!(feature = "pure-rust") || variant_has_explicit_wrapper(&variant.attrs) {
            return None;
        }
        let has_leaf = |attrs: &[Attribute]| {
            attrs
                .iter()
                .any(|a| a.path() == &syn::parse_quote!(adze::leaf))
        };
        // Like the producer, a tuple with a local converter still refers
        // to a grammar type. An ordinary tuple keeps its constructor.
        let field = match &variant.fields {
            Fields::Unnamed(tuple) if tuple.unnamed.len() == 1 => {
                let field = tuple.unnamed.first()?;
                if is_skipped_field(field) || !(has_leaf(&field.attrs) || has_leaf(&variant.attrs))
                {
                    return None;
                }
                field
            }
            fields => single_named_field(fields)?,
        };
        let attrs = if has_leaf(&field.attrs) {
            &field.attrs
        } else {
            &variant.attrs
        };
        if declares_matcher(attrs) {
            return None;
        }
        let Type::Path(path) = filter_inner_type(&field.ty, &HashSet::from(["Box", "Spanned"]))
        else {
            return None;
        };
        let name = path.path.get_ident()?.to_string();
        Some(Self {
            field,
            attrs,
            binding: FieldBinding {
                label: named_label(field).unwrap_or_else(|| format!("{owner}_{}_0", variant.ident)),
                token: lexical.get(&name)?.clone(),
            },
            name,
        })
    }

    fn wrapper_key(&self) -> (String, String) {
        (self.binding.label.clone(), self.name.clone())
    }
}

fn declares_matcher(attrs: &[Attribute]) -> bool {
    leaf_params(attrs).ok().flatten().is_some_and(|params| {
        params
            .iter()
            .any(|param| param.path == "text" || param.path == "pattern")
    })
}

// Tree-sitter keeps a named rule for an inline field that declares a
// matcher. Test both the emitted field label and its grammar identity
// before variant_node unwraps a single child. A user-supplied transform
// on a reference does not itself introduce a matcher.
fn tree_sitter_variant_field(variant: &Variant, path: &str) -> Option<(String, String)> {
    if cfg!(feature = "pure-rust")
        || variant_has_explicit_wrapper(&variant.attrs)
        || (variant.fields.len() > 1 && parsed_field_count(&variant.fields) == 1)
    {
        return None;
    }
    // A single tuple matcher is emitted directly. A transform without a
    // matcher still consumes the referenced type through its field.
    if let Fields::Unnamed(tuple) = &variant.fields
        && tuple.unnamed.len() == 1
    {
        let field = tuple.unnamed.first()?;
        let attrs = if leaf_params(&field.attrs).ok()?.is_some() {
            &field.attrs
        } else {
            &variant.attrs
        };
        if leaf_params(attrs).ok()?.is_none() || declares_matcher(attrs) {
            return None;
        }
        let Type::Path(ty) = filter_inner_type(&field.ty, &HashSet::from(["Spanned", "Box"]))
        else {
            return None;
        };
        let symbol = ty.path.get_ident()?.to_string();
        return Some((
            named_label(field).unwrap_or_else(|| format!("{path}_0")),
            symbol,
        ));
    }
    let helpers = generated_field_helpers(path, &variant.fields, false).ok()?;
    for (i, field) in variant.fields.iter().enumerate() {
        if is_skipped_field(field)
            || vector_field(field)
            || try_extract_inner_type(&field.ty, "Option", &HashSet::from(["Spanned", "Box"])).1
            || !declares_matcher(&field.attrs)
        {
            continue;
        }
        let label = named_label(field).unwrap_or_else(|| format!("{path}_{i}"));
        let symbol = format!("{path}_{}", helpers.get(&i).unwrap_or(&label));
        return Some((label, symbol));
    }
    None
}

/// One part of an inline variant in a Tree-sitter tree.
struct ShapePart {
    label: String,
    kind: String,
    required: bool,
}

/// The kind of the node that a present field has in a Tree-sitter tree.
/// `symbol` is the name of the rule that the generator adds for the field.
/// Tree-sitter shows the children of a hidden rule instead of the rule, so a
/// name with a leading underscore says nothing about the kind.
fn tree_sitter_field_kind(field: &Field, symbol: String) -> Option<String> {
    let wrappers = HashSet::from(["Spanned", "Box"]);
    let (inner, _) = try_extract_inner_type(&field.ty, "Option", &wrappers);
    let kind = if try_extract_inner_type(&inner, "Vec", &wrappers).1 {
        format!("{symbol}_vec_contents")
    } else if declares_matcher(&field.attrs) {
        symbol
    } else if let Type::Path(ty) = filter_inner_type(&inner, &wrappers) {
        ty.path.get_ident()?.to_string()
    } else {
        return None;
    };
    (!kind.starts_with('_')).then_some(kind)
}

/// Whether a field may have no node of its own.
fn can_be_absent(field: &Field) -> bool {
    let wrappers = HashSet::from(["Spanned", "Box"]);
    let (inner, optional) = try_extract_inner_type(&field.ty, "Option", &wrappers);
    optional
        || (try_extract_inner_type(&inner, "Vec", &wrappers).1
            && !adze_common::is_non_empty_list(&field.attrs))
}

/// Fields that may be absent and share their label with a later field, with
/// the node kind that tells them apart. When such a field is absent, the next
/// node with its label belongs to the later field.
fn shared_label_kinds(fields: &Fields, path: &str, inline: bool) -> Result<HashMap<usize, String>> {
    let mut kinds = HashMap::new();
    if cfg!(feature = "pure-rust") {
        return Ok(kinds);
    }
    let helpers = generated_field_helpers(path, fields, inline)?;
    let mut later = HashSet::new();
    for (index, field) in fields.iter().enumerate().rev() {
        if is_skipped_field(field) {
            continue;
        }
        let label = named_label(field).unwrap_or_else(|| format!("{path}_{index}"));
        let symbol = format!("{path}_{}", helpers.get(&index).unwrap_or(&label));
        if !later.insert(label)
            && can_be_absent(field)
            && let Some(kind) = tree_sitter_field_kind(field, symbol)
        {
            kinds.insert(index, kind);
        }
    }
    Ok(kinds)
}

/// Extract a field only from a node of its own kind. Extras are passed over
/// first, so that the position of an absent field stays the same.
fn extract_own_kind(kind: &str, extract: Expr) -> Expr {
    let provider = c_provider_ident();
    let other = Ident::new("__adze_other", Span::mixed_site());
    let none = Ident::new("__adze_none", Span::mixed_site());
    syn::parse_quote!({
        let #other = #provider
            && ::adze::__private::extraction::next_field_is_not(cursor, last_idx, #kind);
        let mut #none = ::core::option::Option::None;
        let cursor = if #other { &mut #none } else { &mut *cursor };
        #extract
    })
}

/// The parts of an inline variant with several of them. The Tree-sitter
/// backends use them to recognise a variant that no token of its own
/// identifies. The labels and kinds are the ones that the generator emits.
fn tree_sitter_variant_shape(variant: &Variant, path: &str) -> Result<Option<Vec<ShapePart>>> {
    if cfg!(feature = "pure-rust")
        || variant_has_explicit_wrapper(&variant.attrs)
        || parsed_field_count(&variant.fields) < 2
    {
        return Ok(None);
    }
    let label = |index: usize, field: &Field| -> Result<String> {
        Ok(declared_field_name(&field.attrs)?
            .or_else(|| field.ident.as_ref().map(ToString::to_string))
            .unwrap_or_else(|| format!("{path}_{index}")))
    };
    let parsed = || {
        let fields = variant.fields.iter().enumerate();
        fields.filter(|(_, field)| !is_skipped_field(field))
    };
    let labels = parsed()
        .map(|(index, field)| label(index, field))
        .collect::<Result<Vec<_>>>()?;
    let helpers = generated_field_helpers(path, &variant.fields, false)?;
    let mut shape = Vec::new();
    for ((index, field), label) in parsed().zip(&labels) {
        let symbol = format!("{path}_{}", helpers.get(&index).unwrap_or(label));
        let Some(kind) = tree_sitter_field_kind(field, symbol) else {
            return Ok(None);
        };
        shape.push(ShapePart {
            label: label.clone(),
            kind,
            required: !can_be_absent(field),
        });
    }
    Ok(Some(shape))
}

/// Only an inline alternative can be selected from the parent enum's
/// children. Named wrappers have already been dispatched by node kind.
/// Retain the legacy backend's existing fallback and spelling.
fn shape_arity(variant: &Variant) -> Option<usize> {
    if !cfg!(feature = "pure-rust") {
        return Some(variant.fields.len());
    }
    if variant_has_explicit_wrapper(&variant.attrs)
        || single_named_field(&variant.fields).is_some_and(vector_field)
    {
        return None;
    }
    let count = parsed_field_count(&variant.fields);
    // A sole child plus skipped metadata is emitted in a named wrapper.
    if variant.fields.len() > 1 && count == 1 {
        return None;
    }
    Some(count)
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

// Keep the provider flag out of the resolution context of user closures.
fn c_provider_ident() -> Ident {
    Ident::new("__adze_generated_c", Span::mixed_site())
}

fn gen_field(ident_str: String, native_label: Option<String>, leaf: Field) -> Result<Expr> {
    let leaf_type = leaf.ty;
    let transforms = leaf_transforms(&leaf.attrs)?;

    // A leaf conversion or a unit token cannot descend into another
    // generated constructor. Keep them out of the suspended state.
    let immediate = transforms.transform.is_some()
        || transforms.try_transform.is_some()
        || matches!(&leaf_type, Type::Tuple(tuple) if tuple.elems.is_empty());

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

    if !cfg!(feature = "pure-rust") {
        let provider = c_provider_ident();
        let label = match native_label {
            Some(native) if native != ident_str => quote! {
                if #provider { #ident_str } else { #native }
            },
            _ => quote!(#ident_str),
        };
        if immediate {
            return Ok(syn::parse_quote!({
                ::adze::__private::extract_field_c_try::<#leaf_type,_>(
                    cursor, source, last_idx, #label, #closure_expr, #provider
                )?
            }));
        }
        return Ok(syn::parse_quote!({
            ::adze::__private::extraction::field_with_policy::<#leaf_type,_>(
                &__adze_stack, cursor, source, last_idx, #label, #closure_expr, #provider
            ).await?
        }));
    }
    if immediate {
        return Ok(syn::parse_quote!({
            ::adze::__private::extract_field_try::<#leaf_type,_>(
                cursor, source, last_idx, #ident_str, #closure_expr
            )?
        }));
    }

    Ok(syn::parse_quote!({
        ::adze::__private::extraction::field::<#leaf_type,_>(
            &__adze_stack, cursor, source, last_idx, #ident_str, #closure_expr
        ).await?
    }))
}

fn direct_leaf(
    field: &Field,
    leaf_attr_source: &[Attribute],
    variant_ident: Option<&Ident>,
    containing_type: &Ident,
) -> Result<Expr> {
    // For leaf variants, extract directly from the node without navigating to children
    let leaf_type = &field.ty;
    let transforms = leaf_transforms(leaf_attr_source)?;

    let mut non_leaf = HashSet::new();
    non_leaf.insert("Spanned");
    non_leaf.insert("Box");
    non_leaf.insert("Option");
    non_leaf.insert("Vec");

    let immediate = transforms.transform.is_some() || transforms.try_transform.is_some();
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

    let value = if immediate {
        quote! {
            <#leaf_type as ::adze::Extract<_>>::try_extract(
                ::core::option::Option::Some(node), source, 0, #closure_expr
            )?
        }
    } else {
        quote! {
            <#leaf_type as ::adze::Extract<_>>::__adze_extract(
                &__adze_stack, ::core::option::Option::Some(node), source, 0, #closure_expr
            ).await?
        }
    };
    let construct = match (variant_ident, &field.ident) {
        (Some(variant), Some(member)) => quote!(#containing_type::#variant { #member: #value }),
        (Some(variant), None) => quote!(#containing_type::#variant(#value)),
        (None, _) => quote!(#containing_type(#value)),
    };
    Ok(syn::parse_quote!(::core::result::Result::Ok(#construct)))
}

fn gen_struct_or_variant(
    fields: Fields,
    variant_ident: Option<Ident>,
    containing_type: Ident,
    container_attrs: Vec<Attribute>,
) -> Result<Expr> {
    let single_field = match &fields {
        Fields::Unnamed(tuple) if tuple.unnamed.len() == 1 => tuple.unnamed.first(),
        _ if !variant_has_explicit_wrapper(&container_attrs) => single_named_field(&fields),
        _ => None,
    };
    let mut lexical_struct = None;
    if let Some(field) = single_field {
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
        let direct_struct = variant_ident.is_none()
            && field.ident.is_none()
            && (!cfg!(feature = "pure-rust") || (!is_skipped_field(field) && !vector_field(field)))
            && declares_matcher(leaf_attr_source);
        if direct_struct
            || (variant_ident.is_some()
                && (is_leaf || (field.ident.is_some() && vector_field(field))))
        {
            let direct = direct_leaf(
                field,
                leaf_attr_source,
                variant_ident.as_ref(),
                &containing_type,
            )?;
            if !direct_struct {
                return Ok(direct);
            }
            // A lexical newtype may have been inlined into its parent. In
            // that case the current node is the declared terminal itself.
            // An actual wrapper still binds its own child slot.
            lexical_struct = if cfg!(feature = "pure-rust") {
                leaf_token_kind(leaf_attr_source, true).map(|kind| {
                    quote! {
                        if node.children.is_empty() && node.kind() == #kind {
                            return #direct;
                        }
                    }
                })
            } else {
                let provider = c_provider_ident();
                Some(quote! {
                    if #provider { return #direct; }
                })
            };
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
                ty: syn::parse_quote!(()),
            };

            gen_field("unit".to_string(), None, dummy_field)?
        };
        vec![ParamOrField::Param(expr)]
    } else {
        // Pure Rust tuple extraction uses semantic child indices. Skipped fields
        // consume no children. Keep the original field indices for the C backend.
        let inline_operators = !cfg!(feature = "pure-rust")
            && container_attrs.iter().any(|a| {
                a.path() == &syn::parse_quote!(adze::prec)
                    || a.path() == &syn::parse_quote!(adze::prec_left)
                    || a.path() == &syn::parse_quote!(adze::prec_right)
            });
        let path = match &variant_ident {
            Some(variant) => format!("{containing_type}_{variant}"),
            None => containing_type.to_string(),
        };
        let own_kinds = shared_label_kinds(&fields, &path, inline_operators)?;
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
                    // Only pure Rust tuples use a semantic child index. The C
                    // producer emits an explicit FIELD, defaulting to the
                    // constructor path and original Rust slot for tuples.
                    // A short, unlabelled precedence operator is emitted
                    // without a FIELD. Its anonymous kind is the literal.
                    let operator = if inline_operators
                        && !variable_field(field)
                        && declared_field_name(&field.attrs)?.is_none()
                    {
                        leaf_token_kind(&field.attrs, true).filter(|text| text.len() <= 2)
                    } else {
                        None
                    };
                    let ident_str = match (operator, &field.ident) {
                        (Some(text), _) => text,
                        (_, Some(ident)) => {
                            declared_field_name(&field.attrs)?.unwrap_or_else(|| ident.to_string())
                        }
                        (_, None) if cfg!(feature = "pure-rust") => (i - skipped).to_string(),
                        (_, None) => declared_field_name(&field.attrs)?
                            .unwrap_or_else(|| format!("{path}_{i}")),
                    };

                    let native_label = (!cfg!(feature = "pure-rust")).then(|| {
                        field
                            .ident
                            .as_ref()
                            .map(Ident::to_string)
                            .unwrap_or_else(|| i.to_string())
                    });
                    let mut slot = field.clone();
                    // A container-level matcher converts the same newtype in
                    // both branches. Its output need not implement Extract.
                    if lexical_struct.is_some()
                        && !slot
                            .attrs
                            .iter()
                            .any(|a| a.path() == &syn::parse_quote!(adze::leaf))
                    {
                        slot.attrs.extend(
                            container_attrs
                                .iter()
                                .filter(|a| a.path() == &syn::parse_quote!(adze::leaf))
                                .cloned(),
                        );
                    }
                    let extract = gen_field(ident_str, native_label, slot)?;
                    match own_kinds.get(&i) {
                        Some(kind) => extract_own_kind(kind, extract),
                        None => extract,
                    }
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

    let cursor = if cfg!(feature = "pure-rust") && matches!(fields, Fields::Named(_)) {
        quote!(::adze::__private::extraction::fields_with_descriptor(
            node,
            &LANGUAGE_DESCRIPTOR_V2
        ))
    } else {
        quote!(::adze::__private::extraction::fields(node))
    };
    Ok(syn::parse_quote!({
        #lexical_struct
        let (mut __adze_cursor, mut __adze_at) = #cursor;
        let cursor = &mut __adze_cursor;
        let last_idx = &mut __adze_at;
        ::core::result::Result::Ok(#construct_expr)
    }))
}

/// Generate one fallible body for both backends and all leaf styles.
/// Only the compatibility entry point lacks a Result channel. Downstream
/// callers can still implement the open trait without the hidden method.
fn generated_extract(
    name: &Ident,
    grammar: &str,
    kind: &str,
    body: proc_macro2::TokenStream,
) -> Item {
    let is_source_file = (name == "source_file").then(|| {
        quote! { const IS_SOURCE_FILE: bool = true; }
    });
    let grammar_name = cfg!(feature = "pure-rust").then(|| {
        quote! {
            const GRAMMAR_NAME: &'static str = #grammar;
            #is_source_file
        }
    });
    let c_provider = (!cfg!(feature = "pure-rust")).then(|| {
        let key = adze_common::generated_c_wrapper_key(grammar);
        let provider = c_provider_ident();
        quote! {
            let #provider = ::core::option_env!(#key) == ::core::option::Option::Some("1");
        }
    });
    let missing = format!("Extract called with None node for {kind} {{}}");
    syn::parse_quote! {
        impl ::adze::Extract<#name> for #name {
            type LeafFn = ();
            #grammar_name

            fn extract(
                node: ::core::option::Option<::adze::__private::extraction::Node<'_>>,
                source: &[u8],
                last_idx: usize,
                leaf_fn: ::core::option::Option<&Self::LeafFn>,
            ) -> Self {
                <Self as ::adze::Extract<Self>>::try_extract(node, source, last_idx, leaf_fn)
                    .unwrap_or_else(|error| panic!("{error}"))
            }

            fn try_extract(
                node: ::core::option::Option<::adze::__private::extraction::Node<'_>>,
                source: &[u8],
                last_idx: usize,
                _leaf_fn: ::core::option::Option<&Self::LeafFn>,
            ) -> ::core::result::Result<Self, ::adze::errors::ParseError> {
                ::adze::__private::extraction::run::<Self>(node, source, last_idx)
            }

            fn __adze_extract<'tree>(
                stack: &::adze::__private::extraction::Stack<'tree>,
                node: ::core::option::Option<::adze::__private::extraction::Node<'tree>>,
                source: &'tree [u8],
                last_idx: usize,
                _leaf_fn: ::core::option::Option<&Self::LeafFn>,
            ) -> impl ::core::future::Future<Output = ::core::result::Result<Self, ::adze::errors::ParseError>> {
                let constructor = move |__adze_stack| async move {
                    let ::core::option::Option::Some(node) = node else {
                        return ::core::result::Result::Err(::adze::errors::ParseError {
                            reason: ::adze::errors::ParseErrorReason::MissingToken(
                                format!(#missing, stringify!(#name))
                            ),
                            start: last_idx,
                            end: last_idx,
                            expected: ::std::vec::Vec::new(),
                        });
                    };
                    #c_provider
                    #body
                };
                stack.construct(node, last_idx, constructor)
            }
        }
    }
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

    let mut root = None;
    for item in &new_contents {
        let (ident, attrs) = match item {
            Item::Enum(ItemEnum { ident, attrs, .. })
            | Item::Struct(ItemStruct { ident, attrs, .. }) => (ident, attrs),
            _ => continue,
        };
        for language in attrs
            .iter()
            .filter(|attr| attr.path() == &syn::parse_quote!(adze::language))
        {
            if let Some(first) = root {
                let message = if first == ident {
                    format!(
                        "duplicate `#[adze::language]` on `{ident}`. Keep the first attribute and remove this one"
                    )
                } else {
                    format!(
                        "duplicate `#[adze::language]` on `{ident}`; `{first}` is already the grammar root. Annotate only one type as the parse entry point"
                    )
                };
                return Err(syn::Error::new_spanned(language, message));
            }
            root = Some(ident);
        }
    }
    let root_type = root
        .ok_or_else(|| {
            syn::Error::new(
                Span::call_site(),
                "Each parser must have the root type annotated with `#[adze::language]`",
            )
        })?
        .clone();

    validate_leaf_attrs(&new_contents)?;
    let lexical: HashMap<_, _> = new_contents.iter().filter_map(lexical_newtype).collect();
    let mut transformed: Vec<Item> = new_contents
        .iter()
        .cloned()
        .map(|c| match c {
            Item::Enum(mut e) => {
                    adze_common::name_indistinct_variants(&mut e);
                    let enum_name = &e.ident;
                    let kind = Ident::new("__adze_kind", Span::mixed_site());
                    let mut variant_arity_counts = HashMap::<usize, usize>::new();
                    let mut bindings = HashMap::new();
                    let mut references = HashMap::new();
                    for variant in &e.variants {
                        let binding = if let Some(reference) = LexicalReference::for_variant(variant, enum_name, &lexical) {
                            *references.entry(reference.wrapper_key()).or_insert(0usize) += 1;
                            Some(reference.binding)
                        } else {
                            FieldBinding::tuple(variant).or_else(|| FieldBinding::declared(variant))
                        };
                        if let Some(binding) = binding {
                            *bindings.entry(binding).or_insert(0usize) += 1;
                        }
                    }
                    for arity in e.variants.iter().filter_map(shape_arity) {
                        *variant_arity_counts.entry(arity).or_insert(0) += 1;
                    }

                    let mut vector_variants = Vec::new();
                    let mut selected_fields = Vec::new();
                    let mut c_field_variants = Vec::new();
                    let mut c_shape_variants = Vec::new();
                    let provider = c_provider_ident();
                    let variant_detection_logic = e.variants.iter().map(|v| {
                        let extract_expr = gen_struct_or_variant(
                            v.fields.clone(),
                            Some(v.ident.clone()),
                            e.ident.clone(),
                            v.attrs.clone(),
                        )?;

                        let enum_name_str = e.ident.to_string();
                        let variant_name = v.ident.to_string();
                        let expected_symbol = format!("{}_{}", enum_name_str, variant_name);
                        if let Some((label, symbol)) = tree_sitter_variant_field(v, &expected_symbol) {
                            let matched = Ident::new("__adze_field", Span::mixed_site());
                            let single_reference = matches!(&v.fields, Fields::Unnamed(f) if f.unnamed.len() == 1);
                            let take_child = single_reference.then(|| quote! { let node = #matched; });
                            // A reference can be the shared prefix of a longer arm.
                            // Never run its transform on a partial match.
                            let complete = single_reference.then(|| quote! {
                                && node.children(&mut node.walk()).filter(|n| !n.is_extra()).nth(1).is_none()
                            });
                            // A repeated label can belong to several children. Only
                            // the one with this alternative's matcher identifies it.
                            c_field_variants.push(quote! {
                                if let ::core::option::Option::Some(#matched) = node
                                    .children_by_field_name(#label, &mut node.walk())
                                    .find(|child| node.kind() == #enum_name_str && !child.is_extra() && child.is_named() && child.kind() == #symbol #complete)
                                {
                                    #take_child
                                    return #extract_expr;
                                }
                            });
                            // Independent providers can emit the explicit
                            // constructor wrapper instead of inline fields.
                            return Ok(quote! {
                                if !#provider && #kind == #expected_symbol {
                                    return #extract_expr;
                                }
                            });
                        }

                        if let Some(shape) = tree_sitter_variant_shape(v, &expected_symbol)? {
                            let parts = shape.iter().map(|ShapePart { label, kind, required }| quote!((#label, #kind, #required)));
                            c_shape_variants.push(quote! {
                                if ::adze::__private::extraction::has_shape(node, #enum_name_str, &[#(#parts),*]) {
                                    return #extract_expr;
                                }
                            });
                        }

                        // The producer retains a declared wrapper when multiple
                        // transforms share the same token spelling and label.
                        // Do not guess from declaration order or replay a regex.
                        let selected_field = if let Some(reference) = LexicalReference::for_variant(v, enum_name, &lexical) {
                            let direct = direct_leaf(reference.field, reference.attrs, Some(&v.ident), enum_name)?;
                            let wrapper = references.get(&reference.wrapper_key()) == Some(&1);
                            Some(reference.binding.selection(
                                &kind, &direct, &bindings, Some((&reference.name, wrapper))
                            ))
                        } else if let Some(binding) = FieldBinding::tuple(v) {
                            Some(binding.selection(&kind, &extract_expr, &bindings, None))
                        } else if let Some(binding) = FieldBinding::declared(v) {
                            let wrapper = format!("{expected_symbol}_{}", binding.label);
                            Some(binding.selection(&kind, &extract_expr, &bindings, Some((&wrapper, true))))
                        } else if !variant_has_explicit_wrapper(&v.attrs)
                            && let Some(field) = single_named_field(&v.fields).filter(|field| vector_field(field))
                            && let Some(label) = named_label(field)
                        {
                            let carrier = format!("{expected_symbol}_{label}_vec_contents");
                            vector_variants.push(quote! {
                                (#carrier, #label, node) => return #extract_expr,
                            });
                            return Ok(quote! {});
                        } else {
                            None
                        };
                        let named = (!cfg!(feature = "pure-rust")).then(|| quote!( && (!#provider || node.is_named()) ));
                        selected_fields.extend(selected_field);
                        let detection_expr = quote! {
                            if #kind == #expected_symbol #named {
                                return #extract_expr;
                            }
                        };

                        Ok(detection_expr)
                    }).collect::<Result<Vec<_>>>()?;

                    let inline_alternatives = alternatives::inline_alternatives(&e, &kind)?;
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
                        ).ok()?;

                        Some(quote! {
                            if #kind == stringify!(#enum_name) && child_count == #arity {
                                return #extract_expr;
                            }
                        })
                    }).collect::<Vec<_>>();

                    let mut tuple_literals = HashMap::new();
                    for literal in e.variants.iter().filter_map(tuple_literal) {
                        *tuple_literals.entry(literal).or_insert(0usize) += 1;
                    }
                    let mut native_leaf = Vec::new();
                    let mut leaf_variant_detection = e.variants.iter().filter_map(|v| {
                        // Pure-Rust wrapped variants use their named identity,
                        // never a sibling's inline token. Keep the legacy C
                        // backend's existing extraction output unchanged.
                        if cfg!(feature = "pure-rust") && (variant_has_explicit_wrapper(&v.attrs)
                            || FieldBinding::declared(v).is_some()
                            || FieldBinding::tuple(v).is_some()
                            || LexicalReference::for_variant(v, enum_name, &lexical).is_some()) {
                            return None;
                        }
                        let named = named_leaf(&v.fields);
                        let leaf_attr_source = if let Some(field) = named {
                            Some(&field.attrs)
                        } else if let Fields::Unnamed(ref unnamed) = v.fields {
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
                        ).ok()?;

                        // Dispatch from the selected native identity for both
                        // literal and regex leaves. Never replay a regex or
                        // try another variant after a selected conversion fails.
                        let field_test = if let Some(field) = named {
                            let label = named_label(field)?;
                            Some(quote! { && node.field_name() == ::core::option::Option::Some(#label) })
                        } else {
                            None
                        };
                        // A literal shared with a named field or a separator
                        // is one token, and either use can give it its name.
                        // Accept both spellings of this variant's own text,
                        // from this grammar only and for one arm only.
                        if cfg!(feature = "pure-rust")
                            && let Some(literal) = tuple_literal(v)
                        {
                            let matches = literal.matches(&kind, true);
                            let unique = tuple_literals.get(&literal) == Some(&1);
                            return unique.then(|| quote! {
                                if ::adze::__private::extraction::same_language(node, &LANGUAGE)
                                    && #matches
                                {
                                    return #extract_expr;
                                }
                            });
                        }
                        match leaf_token_kind(leaf_attr_source, named.is_some()) {
                            Some(expected_kind) => {
                                if !cfg!(feature = "pure-rust") {
                                    let native_kind = format!("\"{expected_kind}\"");
                                    return Some(quote! {
                                        if (#provider && !node.is_named() && #kind == #expected_kind)
                                            || (!#provider && #kind == #native_kind)
                                        {
                                            return #extract_expr;
                                        }
                                    });
                                }
                                Some(quote! {
                                    if #kind == #expected_kind #field_test {
                                        return #extract_expr;
                                    }
                                })
                            }
                            None if named.is_some() => None,
                            None if !cfg!(feature = "pure-rust") => {
                                native_leaf.push(extract_expr);
                                None
                            }
                            None => Some(quote! {
                                return #extract_expr;
                            }),
                        }
                    }).collect::<Vec<_>>();

                    // Independent grammars have no generated regex aliases.
                    // An unlabelled native leaf has a unique conversion only
                    // if one arm can consume it. Never guess between arms.
                    if let [extract_expr] = native_leaf.as_slice() {
                        leaf_variant_detection.push(quote! {
                            if !#provider {
                                return #extract_expr;
                            }
                        });
                    }
                    // A token of a variant is conclusive, so shapes come last.
                    c_field_variants.append(&mut c_shape_variants);
                    let generated_fields = (!c_field_variants.is_empty()).then(|| quote! {
                        if #provider {
                            #(#c_field_variants)*
                        }
                    });

                    e.attrs.retain(|a| !is_sitter_attr(a));
                    e.variants.iter_mut().for_each(|v| {
                        v.attrs.retain(|a| !is_sitter_attr(a));
                        v.fields.iter_mut().for_each(|f| {
                            f.attrs.retain(|a| !is_sitter_attr(a));
                        });
                    });

                    let (shape_detection, detail, start, end) = if cfg!(feature = "pure-rust") {
                        (
                            quote! { #(#unique_shape_variant_detection)* },
                            quote!(format!(
                                "Could not determine enum variant from tree structure: node kind='{}', symbol={}, child_count={}",
                                #kind, node.symbol, node.children.len()
                            )),
                            quote!(node.start_byte),
                            quote!(node.end_byte),
                        )
                    } else {
                        (
                            quote! {},
                            quote!(format!(
                                "Could not determine enum variant from tree structure: node kind='{}', child_count={}",
                                #kind, node.child_count()
                            )),
                            quote!(node.start_byte()),
                            quote!(node.end_byte()),
                        )
                    };
                    let leaf_detection = (!leaf_variant_detection.is_empty()).then(|| quote! {
                        if child_count == 0 {
                            #(#leaf_variant_detection)*
                        }
                    });
                    let vector_detection = (!vector_variants.is_empty()).then(|| quote! {
                        if let ::core::option::Option::Some(selected) =
                            ::adze::__private::selected_vector(node, &LANGUAGE_DESCRIPTOR_V2, stringify!(#enum_name))
                        {
                            match selected {
                                #(#vector_variants)*
                                _ => {}
                            }
                        }
                    });
                    let variant_node = quote! {
                        ::adze::__private::extraction::variant_node(
                            node, stringify!(#enum_name)
                        )
                    };
                    let own_node = quote! {
                        ::adze::__private::extraction::source_file_variant_node(node)
                    };
                    let variant_node = if enum_name != "source_file" {
                        variant_node
                    } else if cfg!(feature = "pure-rust") {
                        own_node
                    } else {
                        // An independent parser can have a root rule of its own.
                        quote! { if #provider { #own_node } else { #variant_node } }
                    };
                    let extract_impl = generated_extract(enum_name, &grammar_name_str, "enum", quote! {
                        #vector_detection
                        #generated_fields
                        let (node, #kind, child_count) = #variant_node;
                        // Check field identity before a literal can be mistaken
                        // for a sibling's constructor name.
                        #(#selected_fields)*
                        #(#variant_detection_logic)*
                        #shape_detection
                        #(#inline_alternatives)*
                        #leaf_detection
                        ::core::result::Result::Err(::adze::errors::ParseError {
                            reason: ::adze::errors::ParseErrorReason::UnexpectedToken(#detail),
                            start: #start,
                            end: #end,
                            expected: ::std::vec::Vec::new(),
                        })
                    });
                    Ok(vec![Item::Enum(e), extract_impl])
            }

            Item::Struct(mut s) => {
                    let struct_name = &s.ident;
                    let extract_expr = gen_struct_or_variant(
                        s.fields.clone(),
                        None,
                        s.ident.clone(),
                        s.attrs.clone(),
                    )?;

                    s.attrs.retain(|a| !is_sitter_attr(a));
                    s.fields.iter_mut().for_each(|f| {
                        f.attrs.retain(|a| !is_sitter_attr(a));
                    });

                    let extract_impl = generated_extract(
                        struct_name, &grammar_name_str, "struct", quote!(#extract_expr)
                    );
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
        let wrapper_key = adze_common::generated_c_wrapper_key(&grammar_name_str);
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
                if ::core::option_env!(#wrapper_key) == ::core::option::Option::Some("1") {
                    ::adze::__private::parse_generated::<#root_type>(input, language, ::core::stringify!(#root_type))
                } else {
                    ::adze::__private::parse::<#root_type>(input, language)
                }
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
    fn ordinary_grammars_delegate_to_a_fallible_constructor() {
        for (kind, text) in [
            ("struct", infallible_struct_text()),
            ("enum", infallible_enum_text()),
        ] {
            assert!(text.contains("fn try_extract"), "{text}");
            assert!(text.contains(":: try_extract ("), "{text}");
            assert!(text.contains("fn __adze_extract"), "{text}");
            assert!(text.contains("stack . construct"), "{text}");
            assert!(text.contains("MissingToken"), "{text}");
            assert!(
                text.contains(&format!("Extract called with None node for {kind}")),
                "{text}"
            );
            assert!(!text.contains("expect ("), "{text}");
        }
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
