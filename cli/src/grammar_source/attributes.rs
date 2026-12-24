//! Module selection does not have Cargo's target or feature configuration.
//! Evaluate only constants, and refuse to guess which path is an input.
use anyhow::{Result, bail, ensure};
use std::path::PathBuf;
use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::{Attribute, Expr, Meta, Token};

fn named(path: &syn::Path, name: &str) -> bool {
    // Rust accepts r#path and r#cfg_attr. A qualified user attribute
    // with the same final segment is not the built-in attribute.
    path.get_ident().is_some_and(|id| id.unraw() == name)
}

fn constant(expr: &Expr) -> Option<bool> {
    if let Expr::Lit(value) = expr
        && let syn::Lit::Bool(value) = &value.lit
    {
        return Some(value.value());
    }
    let Expr::Call(call) = expr else {
        return None;
    };
    let Expr::Path(name) = call.func.as_ref() else {
        return None;
    };
    if named(&name.path, "not") && call.args.len() == 1 {
        return constant(call.args.first()?).map(|value| !value);
    }
    let all = named(&name.path, "all");
    if !all && !named(&name.path, "any") {
        return None;
    }
    let mut value = Some(all);
    for arg in &call.args {
        match constant(arg) {
            Some(result) if result != all => return Some(result),
            None => value = None,
            _ => {}
        }
    }
    value
}

fn cfg_attr(list: &syn::MetaList) -> syn::Result<(Option<bool>, Punctuated<Meta, Token![,]>)> {
    list.parse_args_with(|input: syn::parse::ParseStream| {
        let state = constant(&input.parse::<Expr>()?);
        input.parse::<Token![,]>()?;
        let attrs = Punctuated::parse_terminated(input)?;
        Ok((state, attrs))
    })
}

pub(super) fn conditional(meta: &Meta) -> bool {
    let Meta::List(list) = meta else {
        return false;
    };
    if named(&list.path, "cfg") {
        let active = list.parse_args_with(|input: syn::parse::ParseStream| {
            let expr = input.parse::<Expr>()?;
            input.parse::<Option<Token![,]>>()?;
            Ok(constant(&expr))
        });
        return !matches!(active, Ok(Some(true)));
    }
    if named(&list.path, "cfg_attr")
        && let Ok((active, attrs)) = cfg_attr(list)
    {
        return active != Some(false) && attrs.iter().any(conditional);
    }
    false
}

pub(super) fn module_path(attrs: &[Attribute]) -> Result<Option<PathBuf>> {
    let mut path = None;
    for attr in attrs {
        select_path(&attr.meta, true, &mut path)?;
    }
    Ok(path)
}

fn select_path(meta: &Meta, known: bool, selected: &mut Option<PathBuf>) -> Result<()> {
    if named(meta.path(), "path") {
        ensure!(
            known,
            "cannot resolve a cfg_attr module path without the active Cargo configuration. Select the grammar file directly."
        );
        ensure!(
            selected.is_none(),
            "multiple path attributes on this module"
        );
        if let Meta::NameValue(value) = meta
            && let Expr::Lit(value) = &value.value
            && let syn::Lit::Str(path) = &value.lit
        {
            *selected = Some(path.value().into());
        } else {
            bail!("expected #[path = \"file.rs\"]");
        }
    } else if let Meta::List(list) = meta
        && named(&list.path, "cfg_attr")
    {
        let (active, attrs) = cfg_attr(list)?;
        if active != Some(false) {
            for attr in &attrs {
                select_path(attr, known && active == Some(true), selected)?;
            }
        }
    }
    Ok(())
}
