//! Refuse grammar definitions whose mistake would otherwise be ignored, or
//! only show up later as an error about a generated symbol.

use super::*;

/// Every `#[adze::...]` attribute a grammar module can carry. `field` and
/// `no_inline` are read here and by the grammar macro. The others are also
/// exported as attribute macros.
const ATTRIBUTES: [&str; 16] = [
    "delimited",
    "external",
    "external_scanner",
    "extra",
    "field",
    "grammar",
    "language",
    "leaf",
    "no_inline",
    "prec",
    "prec_dynamic",
    "prec_left",
    "prec_right",
    "repeat",
    "skip",
    "word",
];

/// Number of single-character edits between two attribute names.
fn edit_distance(from: &str, to: &str) -> usize {
    let mut row: Vec<usize> = (0..=to.chars().count()).collect();
    for (i, a) in from.chars().enumerate() {
        let mut left = i + 1;
        let mut diagonal = i;
        for (cell, b) in row.iter_mut().skip(1).zip(to.chars()) {
            let substitute = diagonal + usize::from(a != b);
            diagonal = *cell;
            left = substitute.min(diagonal + 1).min(left + 1);
            *cell = left;
        }
        if let Some(first) = row.first_mut() {
            *first = i + 1;
        }
    }
    row.last().copied().unwrap_or_default()
}

fn known_attributes(attrs: &[Attribute]) -> syn::Result<()> {
    for attr in attrs {
        let mut segments = attr.path().segments.iter();
        let (Some(krate), Some(name), None) = (segments.next(), segments.next(), segments.next())
        else {
            continue;
        };
        // A known name written as `r#name` is refused later, with its own help.
        let name = name.ident.unraw();
        if krate.ident != "adze" || ATTRIBUTES.iter().any(|known| name == known) {
            continue;
        }
        let name = name.to_string();
        let closest = ATTRIBUTES
            .iter()
            .map(|known| (edit_distance(&name, known), known))
            .min()
            .filter(|(distance, _)| *distance <= 2);
        let help = match closest {
            Some((_, known)) => format!("Did you mean `#[adze::{known}]`?"),
            None => format!("Use one of `{}`", ATTRIBUTES.join("`, `")),
        };
        return Err(syn::Error::new_spanned(
            attr,
            format!("unknown attribute `#[adze::{name}]`. {help}"),
        ));
    }
    Ok(())
}

fn repeat_settings(attr: &Attribute) -> syn::Result<()> {
    if matches!(attr.meta, Meta::Path(_)) {
        return Ok(());
    }
    let settings = attr
        .parse_args_with(Punctuated::<NameValueExpr, Token![,]>::parse_terminated)
        .map_err(|error| {
            syn::Error::new(
                error.span(),
                format!(
                    "invalid #[adze::repeat]: {error}. Write `#[adze::repeat(non_empty = true)]`"
                ),
            )
        })?;
    for setting in &settings {
        if setting.path != "non_empty" {
            return Err(syn::Error::new(
                setting.path.span(),
                format!(
                    "unknown #[adze::repeat] parameter `{}`. The only one is `non_empty`",
                    setting.path
                ),
            ));
        }
        if !matches!(
            &setting.expr,
            Expr::Lit(ExprLit {
                lit: Lit::Bool(_),
                ..
            })
        ) {
            return Err(syn::Error::new_spanned(
                &setting.expr,
                "`non_empty` in #[adze::repeat] must be `true` or `false`",
            ));
        }
    }
    Ok(())
}

/// Check the attributes that configure a list. Lowering reads them only
/// where it reaches a `Vec`, so anything it cannot use must stop here.
fn list_field(field: &Field) -> syn::Result<()> {
    let wrappers = HashSet::from(["Spanned", "Box", "Option"]);
    let is_list = try_extract_inner_type(&field.ty, "Vec", &wrappers).1;
    for attr in &field.attrs {
        let name = if attr.path() == &syn::parse_quote!(adze::repeat) {
            repeat_settings(attr)?;
            "repeat"
        } else if attr.path() == &syn::parse_quote!(adze::delimited) {
            attr.parse_args_with(FieldThenParams::parse)
                .map_err(|error| {
                    // Without arguments the parser has no token to point at.
                    let span = match attr.meta {
                        Meta::List(_) => error.span(),
                        _ => attr.span(),
                    };
                    syn::Error::new(
                        span,
                        format!(
                            "invalid #[adze::delimited]: {error}. The attribute needs the separator as a field, such as `#[adze::delimited(#[adze::leaf(text = \",\")] ())]`"
                        ),
                    )
                })?;
            "delimited"
        } else {
            continue;
        };
        if !is_list {
            return Err(syn::Error::new_spanned(
                attr,
                format!(
                    "#[adze::{name}] only applies to a `Vec` field. Change the field type to `Vec<...>` or remove the attribute"
                ),
            ));
        }
    }
    Ok(())
}

/// Report an attribute that the grammar macro would refuse, in the words that
/// lowering uses where it reads the same attribute.
fn leaves(checked: syn::Result<()>, container: &[Attribute], fields: &Fields) -> syn::Result<()> {
    checked.map_err(|error| {
        std::iter::once(container)
            .chain(fields.iter().map(|field| field.attrs.as_slice()))
            .find_map(|attrs| match leaf_parameters(attrs, &mut None) {
                Err(ToolError::SynError { syn_error })
                    if syn_error.span().byte_range() == error.span().byte_range() =>
                {
                    Some(syn_error)
                }
                _ => None,
            })
            .unwrap_or(error)
    })
}

/// The macro implements extraction for the bare type name.
fn generics(name: &Ident, generics: &syn::Generics) -> syn::Result<()> {
    let needs_argument = |param: &&syn::GenericParam| match param {
        syn::GenericParam::Lifetime(_) => true,
        syn::GenericParam::Type(ty) => ty.default.is_none(),
        syn::GenericParam::Const(value) => value.default.is_none(),
    };
    match generics.params.iter().find(needs_argument) {
        Some(param) => Err(syn::Error::new_spanned(
            param,
            format!(
                "grammar type `{name}` cannot have generic parameters. Use concrete types, or move the type out of the grammar module if no rule uses it"
            ),
        )),
        None => Ok(()),
    }
}

fn fields(fields: &Fields) -> syn::Result<()> {
    for field in fields {
        known_attributes(&field.attrs)?;
        let skipped = is_skipped_field(field);
        // A separator can carry its own attributes, including a separator.
        // A malformed one is reported by `list_field`.
        let separator = |attrs: &[Attribute]| delimiter_field(attrs).ok().flatten();
        for separator in
            std::iter::successors(separator(&field.attrs), |s| separator(&s.field.attrs))
        {
            known_attributes(&separator.field.attrs)?;
            if !skipped {
                list_field(&separator.field)?;
            }
        }
        // A skipped field is never read, so its other attributes are inert.
        // Another spelling of `skip` would hide a second value.
        if skipped {
            check_attribute_spelling(field.attrs.iter().filter(|attr| {
                let name = attr.path().segments.last();
                name.is_some_and(|name| name.ident.unraw() == "skip")
            }))?;
        } else {
            list_field(field)?;
        }
    }
    Ok(())
}

/// A struct or variant without fields reads the text of its own leaf.
fn unit(name: &Ident, attrs: &[Attribute], fields: &Fields) -> syn::Result<()> {
    let has = |path| attrs.iter().any(|attr| attr.path() == &path);
    if !matches!(fields, Fields::Unit)
        || has(syn::parse_quote!(adze::leaf))
        || has(syn::parse_quote!(adze::external))
    {
        return Ok(());
    }
    Err(syn::Error::new(
        name.span(),
        format!(
            "`{name}` does not say what text to read. Write `#[adze::leaf(text = \"...\")]` before it"
        ),
    ))
}

/// Check every declaration before lowering interprets any of them.
pub(super) fn declarations(
    items: &[Item],
    grammar: &str,
    root_file: Option<&std::path::Path>,
) -> ToolResult<()> {
    let locate = |checked: syn::Result<()>, span, fields: &Fields, owner: String| {
        checked.map_err(|error| {
            declaration_error(
                error.into(),
                root_file,
                span,
                fields,
                format_args!("grammar `{grammar}`, `{owner}`"),
            )
        })
    };
    // Without a root, the module itself is the mistake to report.
    let has_root = items.iter().any(|item| {
        let (Item::Struct(ItemStruct { attrs, .. }) | Item::Enum(ItemEnum { attrs, .. })) = item
        else {
            return false;
        };
        attrs
            .iter()
            .any(|attr| attr.path() == &syn::parse_quote!(adze::language))
    });
    let unit = |name: &Ident, attrs: &[Attribute], fields: &Fields| {
        if has_root {
            unit(name, attrs, fields)
        } else {
            Ok(())
        }
    };
    for item in items {
        match item {
            Item::Struct(s) => {
                let read = check_leaf(&s.attrs).and_then(|()| check_fields(&s.fields));
                let checked = known_attributes(&s.attrs)
                    .and_then(|()| generics(&s.ident, &s.generics))
                    .and_then(|()| leaves(read, &s.attrs, &s.fields))
                    .and_then(|()| unit(&s.ident, &s.attrs, &s.fields))
                    .and_then(|()| fields(&s.fields));
                locate(checked, s.span(), &s.fields, s.ident.to_string())?;
            }
            Item::Enum(e) => {
                let checked = known_attributes(&e.attrs).and_then(|()| {
                    if e.variants.is_empty() {
                        return Err(syn::Error::new(
                            e.ident.span(),
                            format!(
                                "enum `{}` has no variants, so nothing can match it. Add a variant or remove the enum",
                                e.ident
                            ),
                        ));
                    }
                    generics(&e.ident, &e.generics)?;
                    leaves(leaf_params(&e.attrs).map(drop), &e.attrs, &Fields::Unit)
                });
                locate(checked, e.span(), &Fields::Unit, e.ident.to_string())?;
                for v in &e.variants {
                    let checked = known_attributes(&v.attrs)
                        .and_then(|()| leaves(check_variant(v), &v.attrs, &v.fields))
                        .and_then(|()| unit(&v.ident, &v.attrs, &v.fields))
                        .and_then(|()| fields(&v.fields));
                    locate(
                        checked,
                        v.span(),
                        &v.fields,
                        format!("{}::{}", e.ident, v.ident),
                    )?;
                }
            }
            Item::Type(alias) => {
                let checked = known_attributes(&alias.attrs);
                locate(
                    checked,
                    alias.span(),
                    &Fields::Unit,
                    alias.ident.to_string(),
                )?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// The name becomes part of the generated `tree_sitter_<name>` function.
pub(super) fn grammar_name(name: &LitStr) -> syn::Result<()> {
    let function = format!("tree_sitter_{}", name.value());
    if syn::parse_str::<Ident>(&function).is_ok_and(|ident| ident == function) {
        return Ok(());
    }
    Err(syn::Error::new(
        name.span(),
        format!(
            "grammar name {:?} cannot be used in a function name. Use only letters, digits and underscores, such as \"my_grammar\"",
            name.value()
        ),
    ))
}

/// Return the first referenced rule in `rule` that keeps it from ever
/// matching a finite input, or `None` when it can match one.
fn blocker<'a>(rule: &'a Value, endless: &HashSet<&str>) -> Option<&'a str> {
    let members = || {
        rule.get("members")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    match rule.get("type").and_then(Value::as_str) {
        Some("SYMBOL") => rule
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| endless.contains(name)),
        Some("SEQ") => members().find_map(|member| blocker(member, endless)),
        Some("CHOICE") => {
            let mut first = None;
            for member in members() {
                first = first.or(Some(blocker(member, endless)?));
            }
            first
        }
        Some("REPEAT") => None,
        _ => rule
            .get("content")
            .and_then(|content| blocker(content, endless)),
    }
}

/// Refuse a root type that needs another copy of some type to finish, and
/// so on without end. No input can match it, and the table builder can only
/// report that as missing parser actions.
pub(super) fn root_can_finish(
    rules: &Map<String, Value>,
    root: &str,
    items: &[Item],
    grammar: &str,
    root_file: Option<&std::path::Path>,
) -> ToolResult<()> {
    let mut endless: HashSet<&str> = rules.keys().map(String::as_str).collect();
    loop {
        let before = endless.len();
        for (name, rule) in rules {
            if endless.contains(name.as_str()) && blocker(rule, &endless).is_none() {
                endless.remove(name.as_str());
            }
        }
        if endless.len() == before {
            break;
        }
    }
    // Follow what the root waits for until a type repeats. That type is
    // part of the cycle, while the root may only contain it.
    let mut seen = HashSet::new();
    let mut current = root;
    while endless.contains(current) {
        if !seen.insert(current) {
            let declaration = items.iter().find_map(|item| match item {
                Item::Struct(s) if s.ident == current => Some((&s.ident, item)),
                Item::Enum(e) if e.ident == current => Some((&e.ident, item)),
                _ => None,
            });
            let Some((ident, item)) = declaration else {
                break;
            };
            return Err(declaration_error(
                syn::Error::new(
                    ident.span(),
                    format!(
                        "no input can ever match `{ident}`, because each way to write it needs another `{ident}` inside. Add a variant that ends without one, or make the field that leads back to it an `Option`"
                    ),
                )
                .into(),
                root_file,
                item.span(),
                &Fields::Unit,
                format_args!("grammar `{grammar}`"),
            ));
        }
        let Some(next) = rules.get(current).and_then(|rule| blocker(rule, &endless)) else {
            break;
        };
        current = next;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_exported_attribute_macro_is_known() {
        let macros = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../macro/src/lib.rs");
        let file = syn::parse_file(&std::fs::read_to_string(macros).unwrap()).unwrap();
        let mut found = 0;
        for item in &file.items {
            if let Item::Fn(function) = item
                && function
                    .attrs
                    .iter()
                    .any(|attr| attr.path().is_ident("proc_macro_attribute"))
            {
                let name = function.sig.ident.to_string();
                assert!(ATTRIBUTES.contains(&name.as_str()), "`{name}` is refused");
                found += 1;
            }
        }
        assert_eq!(
            found + 2,
            ATTRIBUTES.len(),
            "field and no_inline have no macro"
        );
    }

    #[test]
    fn edit_distance_counts_single_edits() {
        for (from, to, distance) in [
            ("leaf", "leaf", 0),
            ("leef", "leaf", 1),
            ("extras", "extra", 1),
            ("langauge", "language", 2),
            ("", "leaf", 4),
            ("prec", "", 4),
        ] {
            assert_eq!(edit_distance(from, to), distance, "{from} to {to}");
        }
    }
}
