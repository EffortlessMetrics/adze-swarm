//! Which enum variants need a named rule of their own.
//!
//! The generator and the macro must reach the same answer, so both apply this
//! pass to the declaration before they read it.
use crate::{
    FieldThenParams, NameValueExpr, is_skipped_field, parsed_field_count,
    variant_has_explicit_wrapper,
};
use std::collections::HashMap;
use syn::{
    Attribute, Expr, ExprLit, Field, Fields, Item, ItemEnum, Lit, Token, Type, Variant,
    ext::IdentExt, punctuated::Punctuated,
};

/// The token a field always contributes: whether it is a pattern, and its text.
type Token = (bool, String);

/// The tuple structs of a grammar that hold exactly one matched token, by name.
///
/// A field that refers to such a type looks like the token itself, without a
/// node for the type.
#[derive(Clone, Debug, Default)]
pub struct TokenTypes(HashMap<String, Token>);

impl TokenTypes {
    /// Collect the token types among the declarations of a grammar module.
    #[must_use]
    pub fn new(contents: &[Item]) -> Self {
        Self(contents.iter().filter_map(token_type).collect())
    }

    /// Whether `name` is declared as a tuple struct with one matched token.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    fn get(&self, ty: &Type) -> Option<&Token> {
        let Type::Path(path) = ty else { return None };
        self.0.get(&path.path.get_ident()?.to_string())
    }
}

fn token_type(item: &Item) -> Option<(String, Token)> {
    let Item::Struct(item) = item else {
        return None;
    };
    let Fields::Unnamed(tuple) = &item.fields else {
        return None;
    };
    let field = tuple.unnamed.first()?;
    if tuple.unnamed.len() != 1 || is_skipped_field(field) || is_container(&field.ty) {
        return None;
    }
    let token = leaf_token(&field.attrs).or_else(|| leaf_token(&item.attrs))?;
    Some((item.ident.to_string(), token))
}

/// Give each variant that its tokens cannot identify an explicit wrapper.
///
/// An inline variant is recognised by its number of children and the tokens it
/// always contains. When a tree of this variant can have every such token of
/// another variant of the same length, it can match both. The token may come
/// from an optional field or from a type in `tokens`. The variant then keeps its
/// own node, exactly as if it were declared with `#[adze::no_inline]`. So does
/// a variant without such a token beside another of its length, because the C
/// backends can only recognise an inline variant by a token. So does a variant
/// whose only field is named and may leave out a value, because an absent value
/// leaves no node with its name. So does one whose only field is a list with a
/// separator that is not one token, because the parser does not label that list.
pub fn name_indistinct_variants(item: &mut ItemEnum, tokens: &TokenTypes) {
    let signatures: Vec<_> = item
        .variants
        .iter()
        .map(|variant| signature(variant, tokens))
        .collect();
    for (index, variant) in item.variants.iter_mut().enumerate() {
        let Some(Some(own)) = signatures.get(index) else {
            continue;
        };
        let indistinct = signatures.iter().enumerate().any(|(other, slots)| {
            other != index
                && slots.as_ref().is_some_and(|slots| {
                    own.len() == slots.len()
                        && (own.iter().all(|slot| slot.mandatory.is_none()) || covers(own, slots))
                })
        });
        if indistinct {
            name(variant);
        }
    }
    for variant in &mut item.variants {
        if sole_field_needs_a_name(variant) {
            name(variant);
        }
    }
}

fn name(variant: &mut Variant) {
    variant.attrs.push(syn::parse_quote!(#[adze::no_inline]));
}

/// Whether a variant holds one named field: an optional token, an optional
/// list of tokens, a list with optional elements, or a list whose separator is
/// not one token. A field that refers to a rule outside a list gets a wrapper
/// without this. A tuple field with a token has no label either, so any list or
/// optional token needs the wrapper.
fn sole_field_needs_a_name(variant: &Variant) -> bool {
    let fields = match &variant.fields {
        Fields::Named(fields) => fields,
        Fields::Unnamed(tuple) => {
            return !variant_has_explicit_wrapper(&variant.attrs)
                && sole_token_container(&tuple.unnamed, &variant.attrs).is_some();
        }
        Fields::Unit => return false,
    };
    let mut fields = fields.named.iter();
    let (Some(field), None) = (fields.next(), fields.next()) else {
        return false;
    };
    if is_skipped_field(field) || variant_has_explicit_wrapper(&variant.attrs) {
        return false;
    }
    match container(&field.ty) {
        (_, Some(name)) if name == "Option" => leaf_token(&field.attrs).is_some(),
        (element, Some(_)) => {
            container(element).1.is_some_and(|name| name == "Option")
                || !has_token_separator(&field.attrs)
        }
        (_, None) => false,
    }
}

/// The only field of a tuple struct or tuple variant, if it is a list or
/// optional field of tokens. The matcher can be on the field or on the struct
/// or variant itself.
///
/// Such a field has zero or more tokens. It is never the token itself.
#[must_use]
pub fn sole_token_container<'a>(
    tuple: impl IntoIterator<Item = &'a Field>,
    owner: &[Attribute],
) -> Option<&'a Field> {
    let mut fields = tuple.into_iter();
    let (Some(field), None) = (fields.next(), fields.next()) else {
        return None;
    };
    let token = || leaf_token(&field.attrs).or_else(|| leaf_token(owner));
    (!is_skipped_field(field) && is_container(&field.ty) && token().is_some()).then_some(field)
}

/// The first two inline variants whose fields accept exactly the same input.
///
/// No tree can tell which of them was meant, so a wrapper does not help.
#[must_use]
pub fn identical_variants(item: &ItemEnum) -> Option<(&Variant, &Variant)> {
    let mut seen = Vec::<(Vec<String>, &Variant)>::new();
    for variant in &item.variants {
        if !is_identified_by_children(variant) {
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

/// What one parsed field contributes to the children of an inline variant.
struct Slot {
    /// The token the field always contributes. It identifies the variant.
    mandatory: Option<Token>,
    /// The token that can stand in the place of the field.
    possible: Option<Token>,
}

/// `None` for a variant that extraction does not identify by its children.
fn signature(variant: &Variant, tokens: &TokenTypes) -> Option<Vec<Slot>> {
    is_identified_by_children(variant).then(|| {
        parsed_fields(variant)
            .map(|field| slot(field, tokens))
            .collect()
    })
}

/// False if the variant already has a wrapper, or at most one parsed field.
fn is_identified_by_children(variant: &Variant) -> bool {
    !variant_has_explicit_wrapper(&variant.attrs) && parsed_field_count(&variant.fields) > 1
}

/// Whether a tree of `own` can have every token that identifies `other`.
fn covers(own: &[Slot], other: &[Slot]) -> bool {
    own.iter()
        .zip(other)
        .all(|(own, other)| other.mandatory.is_none() || own.possible == other.mandatory)
}

fn parsed_fields(variant: &Variant) -> impl Iterator<Item = &Field> {
    variant
        .fields
        .iter()
        .filter(|field| !is_skipped_field(field))
}

/// A list or optional field can be empty, so its token identifies nothing. A
/// list also has a node of its own, which is never mistaken for a token.
fn slot(field: &Field, tokens: &TokenTypes) -> Slot {
    let own = leaf_token(&field.attrs);
    let (inner, outer) = container(&field.ty);
    let mandatory = own.clone().filter(|_| outer.is_none());
    let possible = if is_list(&field.ty) {
        None
    } else {
        // An optional field can have a `Box` or `Spanned` inside.
        own.or_else(|| tokens.get(container(inner).0).cloned())
    };
    Slot {
        mandatory,
        possible,
    }
}

/// Whether the elements of a list have exactly one token between them, or
/// nothing. A separator can also be a type of its own, or optional.
fn has_token_separator(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .find(|attr| attr.path() == &syn::parse_quote!(adze::delimited))
        .and_then(|attr| attr.parse_args::<FieldThenParams>().ok())
        .is_none_or(|FieldThenParams { field, .. }| {
            leaf_token(&field.attrs).is_some() && !is_container(&field.ty)
        })
}

/// Whether a type is a list or optional, so that it can hold no value or many.
fn is_container(ty: &Type) -> bool {
    container(ty).1.is_some()
}

/// Whether a type is a list, or an optional one.
fn is_list(ty: &Type) -> bool {
    match container(ty) {
        (inner, Some(name)) => name == "Vec" || is_list(inner),
        (_, None) => false,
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
    let token = leaf_token(&field.attrs);
    let shape = type_syntax(&field.ty, token.is_some());
    let modifiers = field
        .attrs
        .iter()
        .filter(|attr| {
            !["doc", "cfg", "allow"]
                .iter()
                .any(|name| attr.path().is_ident(name))
                && attr.path() != &syn::parse_quote!(adze::leaf)
                && attr.path() != &syn::parse_quote!(adze::field)
                && (attr.path() != &syn::parse_quote!(adze::repeat) || is_non_empty(attr))
        })
        .map(|attr| {
            if attr.path() == &syn::parse_quote!(adze::repeat) {
                "non_empty".to_owned()
            } else {
                quote::quote!(#attr).to_string()
            }
        })
        .collect::<Vec<_>>();
    format!("{token:?} {shape} {modifiers:?}")
}

/// The lists and optionals of a field, and the rule they hold if it has one.
fn type_syntax(ty: &Type, token: bool) -> String {
    match container(ty) {
        (inner, Some(name)) => format!("{name}<{}>", type_syntax(inner, token)),
        (_, None) if token => "_".to_owned(),
        (rule, None) => quote::quote!(#rule).to_string(),
    }
}

/// Whether a list field must have an element, as the generator decides it.
#[must_use]
pub fn is_non_empty_list(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .find(|attr| attr.path() == &syn::parse_quote!(adze::repeat))
        .is_some_and(is_non_empty)
}

/// Lowering treats every value but `true` like the default.
fn is_non_empty(repeat: &Attribute) -> bool {
    repeat
        .parse_args_with(Punctuated::<NameValueExpr, Token![,]>::parse_terminated)
        .is_ok_and(|params| {
            params
                .iter()
                .find(|param| param.path == "non_empty")
                .is_some_and(|param| param.expr == syn::parse_quote!(true))
        })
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
        match (segment.ident.unraw().to_string().as_str(), inner) {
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
        name_indistinct_variants(&mut item, &TokenTypes::default());
        item.variants
            .iter()
            .filter(|variant| variant_has_explicit_wrapper(&variant.attrs))
            .map(|variant| variant.ident.to_string())
            .collect()
    }

    #[test]
    fn a_sole_field_without_a_label_names_its_variant() {
        assert_eq!(
            named(syn::parse_quote! {
                enum Value {
                    Token { #[adze::leaf(text = "a")] value: Option<()> },
                    Tokens { #[adze::leaf(text = "b")] value: Box<Option<Vec<()>>> },
                    Cells { value: Vec<Spanned<Option<Cell>>> },
                    Present { #[adze::leaf(text = "c")] value: () },
                    List { value: Vec<Cell> },
                    Rule { value: Option<Cell> },
                    Tuple(#[adze::leaf(text = "d")] Option<()>),
                    #[adze::leaf(text = "e")]
                    Outer(Vec<()>),
                    One(#[adze::leaf(text = "f")] Box<()>),
                    Rules(Vec<Cell>),
                    Split { #[adze::delimited(Comma)] value: Vec<Cell> },
                    Loose { #[adze::delimited(#[adze::leaf(text = ",")] Option<()>)] value: Vec<Cell> },
                    Comma { #[adze::delimited(#[adze::leaf(text = ",")] ())] value: Vec<Cell> },
                }
            }),
            [
                "Token", "Tokens", "Cells", "Tuple", "Outer", "Split", "Loose"
            ]
        );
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
    fn a_token_that_another_field_can_be_does_not_identify_a_variant() {
        let named = |mark: Item, second: Field| {
            let mut item: ItemEnum = syn::parse_quote! {
                enum Item {
                    Before(#[adze::leaf(text = "a")] (), #second),
                    After(Name, #[adze::leaf(text = "b")] ()),
                }
            };
            name_indistinct_variants(&mut item, &TokenTypes::new(&[mark]));
            item.variants
                .iter()
                .map(|variant| variant_has_explicit_wrapper(&variant.attrs))
                .collect::<Vec<_>>()
        };
        let mark: Item = syn::parse_quote!(
            struct Mark(#[adze::leaf(text = "b")] ());
        );
        let whole: Item = syn::parse_quote!(
            #[adze::leaf(text = "b")]
            struct Mark(());
        );
        let other: Item = syn::parse_quote!(
            struct Mark(#[adze::leaf(text = "c")] ());
        );
        let list: Item = syn::parse_quote!(
            struct Mark(#[adze::leaf(text = "b")] Vec<()>);
        );
        let field = |ty: Type| -> Field { syn::parse_quote!(#ty) };
        for ty in [
            syn::parse_quote!(Mark),
            syn::parse_quote!(Box<Mark>),
            syn::parse_quote!(Option<Mark>),
            syn::parse_quote!(Option<Spanned<Mark>>),
        ] {
            assert_eq!(named(mark.clone(), field(ty)), [true, false]);
        }
        let reference = || field(syn::parse_quote!(Mark));
        assert_eq!(named(whole, reference()), [true, false]);
        assert_eq!(named(other, reference()), [false, false]);
        assert_eq!(named(list, reference()), [false, false]);
        // A list has a node of its own. An optional token does not.
        let lists = field(syn::parse_quote!(Option<Vec<Mark>>));
        assert_eq!(named(mark.clone(), lists), [false, false]);
        let optional = syn::parse_quote!(#[adze::leaf(text = "b")] r#Option<()>);
        assert_eq!(named(mark, optional), [true, false]);
    }

    #[test]
    fn a_variant_without_a_token_is_named_beside_one_with_a_token() {
        assert_eq!(
            named(syn::parse_quote! {
                enum Call {
                    Table(Name, Table),
                    Mark(Name, #[adze::leaf(text = "!")] ()),
                }
            }),
            ["Table", "Mark"]
        );
    }

    #[test]
    fn list_syntax_compares_elements_and_effective_settings() {
        let twins = |left: Type, right: Field| {
            let item: ItemEnum = syn::parse_quote! {
                enum Item {
                    One(Name, #[adze::leaf(pattern = "[0-9]+")] #left),
                    Two(Name, #right),
                }
            };
            identical_variants(&item).is_some()
        };
        let digits =
            |ty: Type| -> Field { syn::parse_quote!(#[adze::leaf(pattern = "[0-9]+")] #ty) };
        let list: Type = syn::parse_quote!(Vec<i32>);
        assert!(twins(list.clone(), digits(syn::parse_quote!(Vec<Box<u8>>))));
        assert!(!twins(
            list.clone(),
            digits(syn::parse_quote!(Vec<Option<i32>>))
        ));
        let mut repeated = digits(list.clone());
        repeated
            .attrs
            .push(syn::parse_quote!(#[adze::repeat(non_empty = false)]));
        assert!(twins(list.clone(), repeated.clone()));
        repeated.attrs.pop();
        repeated
            .attrs
            .push(syn::parse_quote!(#[adze::repeat(non_empty = true)]));
        assert!(!twins(list, repeated));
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
