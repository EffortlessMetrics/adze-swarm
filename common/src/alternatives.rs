//! Which enum variants need a named rule of their own.
//!
//! The generator and the macro must reach the same answer, so both apply this
//! pass to the declaration before they read it.
use crate::{NameValueExpr, is_skipped_field, parsed_field_count, variant_has_explicit_wrapper};
use syn::{
    Attribute, Expr, ExprLit, Field, ItemEnum, Lit, Token, Type, Variant, punctuated::Punctuated,
};

/// The token a field always contributes: whether it is a pattern, and its text.
type Token = (bool, String);

/// Give each variant that its tokens cannot identify an explicit wrapper.
///
/// An inline variant is recognised by its number of children and the tokens it
/// always contains. When every such token of another variant of the same length
/// is also in this one, a tree of this variant matches both. It then keeps its
/// own node, exactly as if it were declared with `#[adze::no_inline]`.
pub fn name_indistinct_variants(item: &mut ItemEnum) {
    let signatures: Vec<_> = item.variants.iter().map(signature).collect();
    for (index, variant) in item.variants.iter_mut().enumerate() {
        let Some(Some(own)) = signatures.get(index) else {
            continue;
        };
        let indistinct = signatures.iter().enumerate().any(|(other, tokens)| {
            other != index && tokens.as_ref().is_some_and(|tokens| covers(own, tokens))
        });
        if indistinct {
            variant.attrs.push(syn::parse_quote!(#[adze::no_inline]));
        }
    }
}

/// The first two inline variants whose fields accept exactly the same input.
///
/// No tree can tell which of them was meant, so a wrapper does not help.
#[must_use]
pub fn identical_variants(item: &ItemEnum) -> Option<(&Variant, &Variant)> {
    let mut seen = Vec::<(Vec<String>, &Variant)>::new();
    for variant in &item.variants {
        if signature(variant).is_none() {
            continue;
        }
        let syntax: Vec<_> = parsed_fields(variant).map(field_syntax).collect();
        if let Some((_, first)) = seen.iter().find(|(other, _)| *other == syntax) {
            return Some((first, variant));
        }
        seen.push((syntax, variant));
    }
    None
}

/// `None` for a variant that extraction does not identify by its children: it
/// already has a wrapper, or it holds at most one parsed field.
fn signature(variant: &Variant) -> Option<Vec<Option<Token>>> {
    (!variant_has_explicit_wrapper(&variant.attrs) && parsed_field_count(&variant.fields) > 1)
        .then(|| parsed_fields(variant).map(mandatory_token).collect())
}

fn covers(own: &[Option<Token>], other: &[Option<Token>]) -> bool {
    own.len() == other.len()
        && own
            .iter()
            .zip(other)
            .all(|(own, other)| other.is_none() || own == other)
}

fn parsed_fields(variant: &Variant) -> impl Iterator<Item = &Field> {
    variant
        .fields
        .iter()
        .filter(|field| !is_skipped_field(field))
}

/// A list or optional field can be empty, so its token identifies nothing.
fn mandatory_token(field: &Field) -> Option<Token> {
    let variable = matches!(container(&field.ty).1.as_deref(), Some("Vec" | "Option"));
    if variable {
        None
    } else {
        leaf_token(&field.attrs)
    }
}

/// Like lowering, a pattern takes the place of a text in the same leaf.
fn leaf_token(attrs: &[Attribute]) -> Option<Token> {
    let params = attrs
        .iter()
        .find(|attr| attr.path() == &syn::parse_quote!(adze::leaf))?
        .parse_args_with(Punctuated::<NameValueExpr, Token![,]>::parse_terminated)
        .ok()?;
    let literal = |name: &str| {
        params.iter().find_map(|param| match &param.expr {
            Expr::Lit(ExprLit {
                lit: Lit::Str(value),
                ..
            }) if param.path == name => Some(value.value()),
            _ => None,
        })
    };
    literal("pattern")
        .map(|pattern| (true, pattern))
        .or_else(|| literal("text").map(|text| (false, text)))
}

/// Everything about a field that decides which input it accepts. The Rust type
/// of a token and its conversion do not.
fn field_syntax(field: &Field) -> String {
    let (inner, container) = container(&field.ty);
    let token = leaf_token(&field.attrs);
    let rule = token.is_none().then(|| quote::quote!(#inner).to_string());
    let modifiers = field
        .attrs
        .iter()
        .filter(|attr| {
            !["doc", "cfg", "allow"]
                .iter()
                .any(|name| attr.path().is_ident(name))
                && attr.path() != &syn::parse_quote!(adze::leaf)
                && attr.path() != &syn::parse_quote!(adze::field)
        })
        .map(|attr| quote::quote!(#attr).to_string())
        .collect::<Vec<_>>();
    format!("{container:?} {token:?} {rule:?} {modifiers:?}")
}

/// Look through `Box` and `Spanned`, then name a list or optional container.
fn container(ty: &Type) -> (&Type, Option<String>) {
    let mut ty = ty;
    loop {
        let Type::Path(path) = ty else {
            return (ty, None);
        };
        let Some(segment) = path.path.segments.last() else {
            return (ty, None);
        };
        let inner = match &segment.arguments {
            syn::PathArguments::AngleBracketed(arguments) => {
                arguments.args.iter().find_map(|argument| match argument {
                    syn::GenericArgument::Type(inner) => Some(inner),
                    _ => None,
                })
            }
            _ => None,
        };
        match (segment.ident.to_string().as_str(), inner) {
            ("Box" | "Spanned", Some(inner)) => ty = inner,
            (name @ ("Vec" | "Option"), Some(inner)) => return (inner, Some(name.to_owned())),
            _ => return (ty, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(mut item: ItemEnum) -> Vec<String> {
        name_indistinct_variants(&mut item);
        item.variants
            .iter()
            .filter(|variant| variant_has_explicit_wrapper(&variant.attrs))
            .map(|variant| variant.ident.to_string())
            .collect()
    }

    #[test]
    fn a_variant_without_a_token_names_every_sibling_of_its_length() {
        assert_eq!(
            named(syn::parse_quote! {
                enum Call {
                    Table(Name, Table),
                    Text(Name, #[adze::skip(1)] u8, Text),
                    Mark(Name, #[adze::leaf(text = "!")] ()),
                    Long(Name, Table, Text),
                    One(Name),
                    Unit,
                }
            }),
            ["Table", "Text", "Mark"]
        );
    }

    #[test]
    fn only_the_variant_that_contains_the_other_is_named() {
        assert_eq!(
            named(syn::parse_quote! {
                enum Item {
                    Open(#[adze::leaf(text = "(")] (), Name),
                    Both(#[adze::leaf(text = "(")] (), #[adze::leaf(text = "x")] ()),
                    Other(#[adze::leaf(text = "[")] (), Name),
                }
            }),
            ["Both"]
        );
    }

    #[test]
    fn distinct_tokens_keep_variants_inline() {
        assert!(
            named(syn::parse_quote! {
                enum Item {
                    Add(Box<Item>, #[adze::leaf(text = "+")] (), Box<Item>),
                    Mul(Box<Item>, #[adze::leaf(text = "*")] (), Box<Item>),
                    Word(Box<Item>, #[adze::leaf(pattern = "+")] (), Box<Item>),
                    Label(#[adze::leaf(text = ":")] (), Name, Name),
                }
            })
            .is_empty()
        );
    }

    #[test]
    fn a_token_that_may_be_absent_does_not_identify_a_variant() {
        assert_eq!(
            named(syn::parse_quote! {
                enum Item {
                    Maybe(Name, #[adze::leaf(text = "?")] Option<()>),
                    Many(Name, #[adze::leaf(text = "!")] Box<Vec<()>>),
                }
            }),
            ["Maybe", "Many"]
        );
    }

    #[test]
    fn identical_syntax_ignores_conversions_and_wrappers() {
        let item: ItemEnum = syn::parse_quote! {
            enum Item {
                Number(#[adze::leaf(pattern = "[0-9]+", transform = |v| v.len())] usize, Name),
                Maybe(#[adze::leaf(pattern = "[0-9]+")] Option<()>, Name),
                /// A comment.
                Again {
                    #[adze::leaf(pattern = "[0-9]+")] digits: String,
                    /// Another one.
                    name: Box<Name>,
                },
            }
        };
        let (first, second) = identical_variants(&item).expect("the same syntax");
        assert_eq!(
            (first.ident.to_string(), second.ident.to_string()),
            ("Number".into(), "Again".into())
        );
        let item: ItemEnum = syn::parse_quote! {
            enum Item {
                One(Name, #[adze::leaf(text = "!")] Vec<()>),
                Two(Name, #[adze::repeat(non_empty = true)] #[adze::leaf(text = "!")] Vec<()>),
                #[adze::no_inline]
                Three(Name, #[adze::leaf(text = "!")] Vec<()>),
                Four(Other, #[adze::leaf(text = "!")] Vec<()>),
            }
        };
        assert!(identical_variants(&item).is_none());
    }
}
