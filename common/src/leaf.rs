//! Checks for `#[adze::leaf]` and `#[adze::skip]`, shared by the grammar macro
//! and the generator.
//!
//! The generator reads only the attributes it needs, and the macro reads the
//! rest. With one check, `adze check` refuses what a Cargo build refuses.
use crate::NameValueExpr;
use std::collections::HashSet;
use syn::{
    Attribute, Error, Expr, Fields, Result, Token, Variant, parse_quote, punctuated::Punctuated,
};

const PARAMETERS: [&str; 4] = ["text", "pattern", "transform", "try_transform"];

/// The parameters of the leaf attribute in `attrs`, if there is one.
#[doc(hidden)]
pub fn leaf_params(attrs: &[Attribute]) -> Result<Option<Punctuated<NameValueExpr, Token![,]>>> {
    let mut leaf_attrs = attrs
        .iter()
        .filter(|attr| attr.path() == &parse_quote!(adze::leaf));
    let Some(leaf_attr) = leaf_attrs.next() else {
        return Ok(None);
    };
    if let Some(duplicate) = leaf_attrs.next() {
        return Err(Error::new_spanned(
            duplicate,
            "duplicate `#[adze::leaf]` attribute; combine its parameters into one attribute",
        ));
    }
    let params =
        leaf_attr.parse_args_with(Punctuated::<NameValueExpr, Token![,]>::parse_terminated)?;
    let mut seen = HashSet::new();
    for param in &params {
        let name = param.path.to_string();
        if !PARAMETERS.contains(&name.as_str()) {
            return Err(Error::new_spanned(
                &param.path,
                format!(
                    "unknown `#[adze::leaf]` parameter `{name}`; supported parameters are `text`, `pattern`, `transform` and `try_transform`"
                ),
            ));
        }
        if !seen.insert(name.clone()) {
            return Err(Error::new_spanned(
                &param.path,
                format!("duplicate `#[adze::leaf]` parameter `{name}`; specify it only once"),
            ));
        }
    }
    Ok(Some(params))
}

/// Refuse a leaf attribute that the macro cannot read.
#[doc(hidden)]
pub fn check_leaf(attrs: &[Attribute]) -> Result<()> {
    let params = leaf_params(attrs)?;
    let find = |name: &str| params.iter().flatten().find(|param| param.path == name);
    if let (Some(_), Some(fallible)) = (find("transform"), find("try_transform")) {
        return Err(Error::new_spanned(
            &fallible.expr,
            "cannot specify both `transform` and `try_transform` on the same #[adze::leaf] field",
        ));
    }
    Ok(())
}

/// Check the leaves of a struct or variant and the values of its skipped fields.
#[doc(hidden)]
pub fn check_fields(fields: &Fields) -> Result<()> {
    for field in fields {
        let mut attrs = field.attrs.iter();
        let Some(skip) = attrs.find(|attr| attr.path() == &parse_quote!(adze::skip)) else {
            check_leaf(&field.attrs)?;
            continue;
        };
        if let Some(duplicate) = attrs.find(|attr| attr.path() == &parse_quote!(adze::skip)) {
            return Err(Error::new_spanned(
                duplicate,
                "duplicate `#[adze::skip]` attribute; keep the one with the value for the field",
            ));
        }
        // Extraction uses the skip value and never reads the transforms.
        leaf_params(&field.attrs)?;
        if let Err(error) = skip.parse_args::<Expr>() {
            return Err(Error::new(
                error.span(),
                format!(
                    "invalid #[adze::skip]: {error}. Give one value for the field, such as `#[adze::skip(false)]`"
                ),
            ));
        }
    }
    Ok(())
}

/// Check the leaves of a variant. A tuple variant with one field and the
/// field itself describe the same token, so only one of them can be a leaf.
#[doc(hidden)]
pub fn check_variant(variant: &Variant) -> Result<()> {
    check_leaf(&variant.attrs)?;
    let is_leaf = |attr: &&Attribute| attr.path() == &parse_quote!(adze::leaf);
    if variant.attrs.iter().any(|attr| is_leaf(&attr))
        && let Fields::Unnamed(fields) = &variant.fields
        && fields.unnamed.len() == 1
        && let Some(field) = fields.unnamed.first()
        && let Some(duplicate) = field.attrs.iter().find(is_leaf)
    {
        return Err(Error::new_spanned(
            duplicate,
            format!(
                "duplicate `#[adze::leaf]` on the field of variant `{}`. \
                 Use one attribute on either the variant or its field",
                variant.ident
            ),
        ));
    }
    check_fields(&variant.fields)
}
