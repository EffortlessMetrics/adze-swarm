//! Grammar expansion from annotated Rust types to Tree-sitter JSON.

use std::collections::{HashMap, HashSet};

use adze_common::*;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use syn::{ext::IdentExt, parse::Parse, punctuated::Punctuated, spanned::Spanned, *};
use unicode_normalization::UnicodeNormalization;

use crate::error::{Result as ToolResult, ToolError};
use crate::grammar_js::hidden_pattern_token_name;

mod checks;

// Expansion can refuse a leaf before a JSON grammar exists. Keep its
// original validation error alongside the span used to locate the field.
#[derive(Default)]
struct LexicalExpansion {
    wrappers: IndexMap<String, String>,
    validation: Option<ToolError>,
    // Structs and enums declared in the grammar module. A field without a
    // leaf attribute can only refer to one of these.
    declared_types: Option<HashSet<String>>,
    // Tuple structs that hold one matched token. A named field that refers
    // to one is identified by its label and token, without a wrapper.
    token_types: TokenTypes,
    // The element rule and type of each list with `trailing = true`.
    trailing_elements: Vec<(Value, Type)>,
}

/// Add a generated rule. Two declarations can produce the same name, and the
/// second would then silently change what the first one parses. A root type
/// named `source_file` takes the place of the entry that refers to it.
fn insert_rule(rules: &mut Map<String, Value>, name: String, body: Value) -> ToolResult<()> {
    let entry = json!({ "type": "SYMBOL", "name": name });
    if rules
        .get(&name)
        .is_some_and(|existing| *existing != body && *existing != entry)
    {
        return Err(ToolError::GrammarValidation {
            reason: format!(
                "two declarations need a rule named '{name}'. Rename the type, variant, field or label that leads to it"
            ),
        });
    }
    rules.insert(name, body);
    Ok(())
}

fn record_wrapper_token_relation(lexical: &mut LexicalExpansion, wrapper: &str, token: &str) {
    lexical
        .wrappers
        .insert(wrapper.to_string(), token.to_string());
}

// Match the macro's named_leaf_binding at the producer. Only a new
// matcher emitted by this variant can be its discriminant. A reference
// to another type, including a transform-only leaf, declares no matcher.
fn variant_leaf_binding<'a>(
    variant: &Variant,
    member: &'a Value,
    lexical: &'a LexicalExpansion,
    first_new_wrapper: usize,
) -> Option<(&'a str, &'a str, &'a str)> {
    let Fields::Named(fields) = &variant.fields else {
        return None;
    };
    if fields.named.len() != 1 || member.get("type")? != "FIELD" {
        return None;
    }
    let content = member.get("content")?;
    if content.get("type")? != "SYMBOL" {
        return None;
    }
    let field = member.get("name")?.as_str()?;
    let wrapper = content.get("name")?.as_str()?;
    let (index, _, token) = lexical.wrappers.get_full(wrapper)?;
    (index >= first_new_wrapper).then_some((field, wrapper, token))
}

// A bare named token used more than once stays a syntax rule in the
// C generator. All reductions of the same terminal in this choice must
// be declared together. A direct tuple leaf reduces as the choice itself.
// Keep the matcher distinct from its displayed name (a literal can spell
// exactly the same thing as a hidden pattern).
fn variant_leaf_conflicts(
    choice: &str,
    members: &[Value],
    rules: &Map<String, Value>,
    bindings: &HashMap<(String, String), Vec<String>>,
    conflicts: &mut Vec<Value>,
) {
    let named: HashSet<_> = bindings.values().flatten().map(String::as_str).collect();
    let mut reductions = IndexMap::<_, indexmap::IndexSet<_>>::new();
    for member in members {
        let arm = member
            .get("content")
            .filter(|_| member.get("type").is_some_and(|kind| kind == "FIELD"))
            .unwrap_or(member);
        let (owner, leaf) = match arm.get("type").and_then(Value::as_str) {
            Some("SYMBOL") => {
                let Some(name) = arm.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let Some(body) = rules.get(name) else {
                    continue;
                };
                (name, body)
            }
            _ => (choice, arm),
        };
        if let Some(kind @ ("STRING" | "PATTERN")) = leaf.get("type").and_then(Value::as_str)
            && let Some(value) = leaf.get("value").and_then(Value::as_str)
        {
            reductions.entry((kind, value)).or_default().insert(owner);
        }
    }
    for group in reductions.into_values() {
        if group.len() > 1 && group.iter().any(|name| named.contains(name)) {
            conflicts.push(json!(group));
        }
    }
}

// If both field and displayed kind are shared, the generated extractor
// needs the wrapper as a discriminant. A unique word token must remain
// lexical for the C generator. The pure converter retains its wrapper
// at the ambiguous choice site.
fn preserve_variant_fields(
    bindings: HashMap<(String, String), Vec<String>>,
    rules: &mut Map<String, Value>,
    word: Option<&str>,
) {
    for group in bindings.into_values().filter(|group| group.len() > 1) {
        for wrapper in group {
            if Some(wrapper.as_str()) != word
                && let Some(body) = rules.get_mut(&wrapper)
                && matches!(
                    body.get("type").and_then(Value::as_str),
                    Some("STRING" | "PATTERN")
                )
            {
                let leaf = body.take();
                *body = json!({"type":"SEQ", "members":[leaf]});
            }
        }
    }
}

#[cfg(not(debug_assertions))]
macro_rules! debug_trace {
    ($($arg:tt)*) => {};
}

#[cfg(debug_assertions)]
macro_rules! debug_trace {
    ($($arg:tt)*) => {
        if std::env::var("RUST_LOG")
            .ok()
            .unwrap_or_default()
            .contains("debug")
        {
            eprintln!($($arg)*);
        }
    };
}

/// Grammar JSON key for the alias marked `#[adze::external_scanner]`. Only
/// the pure-Rust builder reads it.
pub(crate) const RUST_SCANNER_KEY: &str = "rust_scanner";

/// Whether a rule contains this exact symbol reference.
fn mentions(rule: &Value, symbol: &Value) -> bool {
    rule == symbol
        || match rule {
            Value::Object(entries) => entries.values().any(|value| mentions(value, symbol)),
            Value::Array(items) => items.iter().any(|item| mentions(item, symbol)),
            _ => false,
        }
}

const MISSING_MATCHER: &str = "this #[adze::leaf] needs a string literal for `text` or `pattern`";

// A present but malformed leaf cannot be treated like an unannotated
// field. That fallback turns the Rust type (e.g. i32) into a rule name.
fn leaf_parameters(
    attrs: &[Attribute],
    validation: &mut Option<ToolError>,
) -> ToolResult<Option<Punctuated<NameValueExpr, Token![,]>>> {
    let Some(attr) = attrs
        .iter()
        .find(|attr| attr.path() == &syn::parse_quote!(adze::leaf))
    else {
        return Ok(None);
    };
    let params = attr
        .parse_args_with(Punctuated::<NameValueExpr, Token![,]>::parse_terminated)
        .map_err(|error| {
            syn::Error::new(error.span(), format!("invalid #[adze::leaf]: {error}"))
        })?;
    if params.is_empty() {
        return Err(syn::Error::new_spanned(attr, MISSING_MATCHER).into());
    }
    // An outer annotation on a tuple variant and a field annotation
    // both describe a token. A malformed matcher must not fall through
    // to the branch that resolves a non-leaf Rust type.
    let has_pattern = params.iter().any(|param| param.path == "pattern");
    for param in &params {
        let key = &param.path;
        if key == "text" || key == "pattern" {
            let Expr::Lit(literal) = &param.expr else {
                return Err(syn::Error::new_spanned(
                    &param.expr,
                    format!("`{key}` in #[adze::leaf] requires a string literal"),
                )
                .into());
            };
            // In a pattern leaf the historical "text = true" option
            // requests the matched spelling. The pattern is still
            // validated below, independent of parameter order.
            if key == "text"
                && has_pattern
                && matches!(&literal.lit, Lit::Bool(flag) if flag.value())
            {
                continue;
            }
            if !matches!(literal.lit, Lit::Str(_)) {
                *validation = Some(ToolError::ExpectedStringLiteral {
                    context: key.to_string(),
                    actual: format!("{:?}", literal.lit),
                });
                return Err(syn::Error::new_spanned(
                    &param.expr,
                    format!("invalid `{key}` matcher in #[adze::leaf]"),
                )
                .into());
            }
        } else if key != "transform" && key != "try_transform" {
            return Err(syn::Error::new(
                key.span(),
                format!("unknown #[adze::leaf] parameter `{key}`. Use `text`, `pattern`, `transform` or `try_transform`"),
            ).into());
        }
    }
    Ok(Some(params))
}

// A leaf with only `transform` or `try_transform` takes its token from a
// grammar type declared in the module. Anywhere else it needs a matcher.
fn missing_matcher_error(attrs: &[Attribute]) -> Option<ToolError> {
    let attr = attrs
        .iter()
        .find(|attr| attr.path() == &syn::parse_quote!(adze::leaf))?;
    Some(syn::Error::new_spanned(attr, MISSING_MATCHER).into())
}

/// Whether `#[adze::delimited(..., trailing = true)]` accepts one more
/// delimiter after the last element.
fn trailing_delimiter(params: &FieldThenParams) -> ToolResult<bool> {
    let mut trailing = None;
    for param in &params.params {
        if param.path != "trailing" {
            return Err(syn::Error::new(
                param.path.span(),
                format!(
                    "unknown #[adze::delimited] option `{}`. The only option is `trailing`",
                    param.path
                ),
            )
            .into());
        }
        let Expr::Lit(ExprLit {
            lit: Lit::Bool(value),
            ..
        }) = &param.expr
        else {
            return Err(
                syn::Error::new(param.expr.span(), "`trailing` takes `true` or `false`").into(),
            );
        };
        if trailing.replace(value.value).is_some() {
            return Err(
                syn::Error::new(param.path.span(), "`trailing` is set twice. Keep one").into(),
            );
        }
    }
    Ok(trailing.unwrap_or(false))
}

/// The rules that can match without any text.
fn nullable_rules(rules: &Map<String, Value>) -> HashSet<&str> {
    let mut nullable = HashSet::new();
    loop {
        let known = nullable.len();
        for (name, rule) in rules {
            if is_nullable(rule, &nullable) {
                nullable.insert(name.as_str());
            }
        }
        if nullable.len() == known {
            return nullable;
        }
    }
}

fn is_nullable(rule: &Value, nullable: &HashSet<&str>) -> bool {
    let text = |key| rule.get(key).and_then(Value::as_str);
    let mut members = rule
        .get("members")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    match text("type") {
        Some("BLANK" | "REPEAT") => true,
        Some("SYMBOL") => text("name").is_some_and(|name| nullable.contains(name)),
        Some("SEQ") => members.all(|member| is_nullable(member, nullable)),
        Some("CHOICE") => members.any(|member| is_nullable(member, nullable)),
        // Tokens always have text. The other rules wrap one rule.
        _ => rule
            .get("content")
            .is_some_and(|content| is_nullable(content, nullable)),
    }
}

/// After an element without text, a trailing delimiter would stand alone.
fn check_trailing_elements(
    elements: &[(Value, Type)],
    rules: &Map<String, Value>,
) -> syn::Result<()> {
    if elements.is_empty() {
        return Ok(());
    }
    let nullable = nullable_rules(rules);
    for (element, ty) in elements {
        if is_nullable(element, &nullable) {
            return Err(syn::Error::new_spanned(
                ty,
                "`trailing = true` needs an element that always has text. This type can be empty",
            ));
        }
    }
    Ok(())
}

fn delimiter_fields(attrs: &[Attribute]) -> impl Iterator<Item = syn::Result<FieldThenParams>> {
    attrs
        .iter()
        .filter(|attr| attr.path() == &syn::parse_quote!(adze::delimited))
        .map(|attr| {
            attr.parse_args_with(FieldThenParams::parse)
                .map_err(|error| {
                    syn::Error::new(
                        error.span(),
                        format!(
                            "invalid #[adze::delimited]: {error}. Write a matcher and a type, \
                             such as `#[adze::delimited(#[adze::leaf(text = \",\")] ())]`"
                        ),
                    )
                })
        })
}

/// The delimiter that applies, which is the first one declared.
fn delimiter_field(attrs: &[Attribute]) -> syn::Result<Option<FieldThenParams>> {
    delimiter_fields(attrs).next().transpose()
}

fn is_word_attr(attr: &Attribute) -> bool {
    attr.path() == &syn::parse_quote!(adze::word)
}

fn is_word(attrs: &[Attribute]) -> bool {
    attrs.iter().any(is_word_attr)
}

/// Give an error its place in the source. The caller still gets `error`
/// itself as the cause, behind a location that says `message`.
fn located(
    error: ToolError,
    span: proc_macro2::Span,
    message: impl std::fmt::Display,
    lexical: &mut LexicalExpansion,
) -> ToolError {
    lexical.validation = Some(error);
    syn::Error::new(span, message).into()
}

/// The same for an error of a whole declaration. One that already has a place
/// keeps it.
fn located_at(name: &syn::Ident, error: ToolError, lexical: &mut LexicalExpansion) -> ToolError {
    match error {
        ToolError::SynError { .. } => error,
        ToolError::GrammarValidation { .. } => located(
            error,
            name.span(),
            "a rule name of this declaration is already taken",
            lexical,
        ),
        _ => located(
            error,
            name.span(),
            "this declaration is not a valid rule",
            lexical,
        ),
    }
}

/// Make the rule named `path` the word token. A grammar has at most one.
fn declare_word(
    word_rule: &mut Option<String>,
    path: &str,
    attrs: &[Attribute],
    lexical: &mut LexicalExpansion,
) -> ToolResult<()> {
    if word_rule.is_some() {
        let span = attrs
            .iter()
            .find(|attr| is_word_attr(attr))
            .map_or_else(proc_macro2::Span::call_site, Spanned::span);
        return Err(located(
            ToolError::MultipleWordRules,
            span,
            "this is a second `#[adze::word]`",
            lexical,
        ));
    }
    *word_rule = Some(path.to_owned());
    Ok(())
}

fn gen_field(
    path: String,
    leaf_type: Type,
    leaf_attrs: Vec<Attribute>,
    word_rule: &mut Option<String>,
    out: &mut Map<String, Value>,
    lexical: &mut LexicalExpansion,
) -> ToolResult<(Value, bool)> {
    if is_word(&leaf_attrs) {
        declare_word(word_rule, &path, &leaf_attrs, lexical)?;
    }

    let leaf_params = leaf_parameters(&leaf_attrs, &mut lexical.validation)?;

    let pattern_param = leaf_params.as_ref().and_then(|p| {
        p.iter()
            .find(|param| param.path == "pattern")
            .map(|p| p.expr.clone())
    });

    let text_param = leaf_params.as_ref().and_then(|p| {
        p.iter()
            .find(|param| param.path == "text")
            .map(|p| p.expr.clone())
    });

    let mut skip_over = HashSet::new();
    skip_over.insert("Spanned");
    skip_over.insert("Box");

    let (inner_type_vec, is_vec) = try_extract_inner_type(&leaf_type, "Vec", &skip_over);
    let (inner_type_option, is_option) = try_extract_inner_type(&leaf_type, "Option", &skip_over);

    if !is_vec && !is_option {
        if let Some(Expr::Lit(lit)) = pattern_param {
            if let Lit::Str(s) = &lit.lit {
                // Validate that the pattern is not empty
                if s.value().is_empty() {
                    lexical.validation = Some(ToolError::GrammarValidation {
                        reason: format!(
                            "Empty patterns are not supported. Token '{}' has an empty pattern value.",
                            path
                        ),
                    });
                    return Err(syn::Error::new(s.span(), "empty pattern in #[adze::leaf]").into());
                }

                insert_rule(
                    out,
                    path.clone(),
                    json!({
                        "type": "PATTERN",
                        "value": s.value(),
                    }),
                )?;
                record_wrapper_token_relation(
                    lexical,
                    &path,
                    &hidden_pattern_token_name(&s.value()),
                );

                Ok((
                    json!({
                        "type": "SYMBOL",
                        "name": path
                    }),
                    is_option,
                ))
            } else {
                Err(ToolError::ExpectedStringLiteral {
                    context: "pattern".to_string(),
                    actual: format!("{:?}", lit.lit),
                })
            }
        } else if let Some(Expr::Lit(lit)) = text_param {
            if let Lit::Str(s) = &lit.lit {
                // Allow empty strings for now - they may be used in some grammars
                // to avoid the EmptyString error

                insert_rule(
                    out,
                    path.clone(),
                    json!({
                        "type": "STRING",
                        "value": s.value(),
                    }),
                )?;
                record_wrapper_token_relation(lexical, &path, &s.value());

                Ok((
                    json!({
                        "type": "SYMBOL",
                        "name": path
                    }),
                    is_option,
                ))
            } else {
                Err(ToolError::ExpectedStringLiteral {
                    context: "text".to_string(),
                    actual: format!("{:?}", lit.lit),
                })
            }
        } else {
            let symbol_name = match filter_inner_type(&leaf_type, &skip_over) {
                Type::Path(p) => {
                    if let [segment] = p.path.segments.iter().collect::<Vec<_>>().as_slice() {
                        let name = segment.ident.to_string();
                        if let Some(declared) = &lexical.declared_types
                            && !declared.contains(&name)
                        {
                            // Expansion matches authored grammar names exactly.
                            // Rust also understands Self, raw identifiers and
                            // Unicode-equivalent spellings. Avoid suggesting a
                            // duplicate or invalid Rust type in those cases.
                            let spelling = name.strip_prefix("r#").unwrap_or(&name);
                            if spelling == "Self"
                                || declared.iter().any(|ty| {
                                    let candidate = ty.strip_prefix("r#").unwrap_or(ty);
                                    candidate.nfc().eq(spelling.nfc())
                                })
                            {
                                return Err(syn::Error::new(
                                    segment.ident.span(),
                                    format!("cannot resolve grammar type `{name}`. Use the exact spelling of a struct or enum in this grammar module"),
                                ).into());
                            }
                            // Check Rust-equivalent spellings before treating
                            // a conversion as a leaf missing its matcher.
                            if let Some(error) = missing_matcher_error(&leaf_attrs) {
                                return Err(error);
                            }
                            return Err(syn::Error::new(
                                segment.ident.span(),
                                format!(
                                    "type `{name}` is not declared as a struct or enum in this grammar module. \
                                     Use the exact name of a grammar struct or enum, \
                                     or set `text` or `pattern` in a single `#[adze::leaf(...)]` to read this field from a token"
                                ),
                            )
                            .into());
                        }
                        name
                    } else {
                        return Err(located(
                            ToolError::ExpectedSingleSegmentPath {
                                actual: format!("{}", p.path.segments.len()),
                            },
                            p.span(),
                            "write only the name of a struct or enum from this grammar module, without a path",
                            lexical,
                        ));
                    }
                }
                Type::Tuple(t) if t.elems.is_empty() => {
                    if let Some(error) = missing_matcher_error(&leaf_attrs) {
                        return Err(error);
                    }
                    // The unit type says nothing about the text to read.
                    return Err(syn::Error::new_spanned(
                        t,
                        "a `()` field needs the text it stands for. Write `#[adze::leaf(text = \"...\")]` before it",
                    )
                    .into());
                }
                other => {
                    return Err(located(
                        ToolError::ExpectedPathType {
                            actual: "non-path type".to_string(),
                        },
                        other.span(),
                        "a field cannot have this type. Use a struct or enum from this grammar module, \
                         or set `text` or `pattern` in `#[adze::leaf(...)]` to read the field from a token",
                        lexical,
                    ));
                }
            };

            Ok((
                json!({
                    "type": "SYMBOL",
                    "name": symbol_name,
                }),
                false,
            ))
        }
    } else if is_vec {
        let element_label = format!("{}_vec_element", path.replace("r#", ""));
        // Check if we need to pass the inner element type name
        let element_path = if path.ends_with("_vec_contents") {
            // This is a recursive call - use the path as-is
            path.clone()
        } else {
            // This is the initial call - we'll generate a _vec_contents rule
            path.clone()
        };

        let (field_json, field_optional) = gen_field(
            element_path,
            inner_type_vec,
            leaf_attrs.clone(),
            word_rule,
            out,
            lexical,
        )?;

        let delimited_params = delimiter_field(&leaf_attrs)?;
        let trailing = delimited_params
            .as_ref()
            .map(trailing_delimiter)
            .transpose()?
            .unwrap_or(false);
        // An absent last element looks the same as a trailing delimiter.
        if trailing && field_optional {
            return Err(syn::Error::new_spanned(
                &leaf_type,
                "`trailing = true` needs an element that is not an `Option`",
            )
            .into());
        }
        if trailing {
            lexical
                .trailing_elements
                .push((field_json.clone(), leaf_type.clone()));
        }

        // A named delimiter is a real grammar child. Promoting it would
        // require a corresponding unfielded child grant on the source owner.
        let token_separator = delimited_params.as_ref().is_none_or(|params| {
            params
                .field
                .attrs
                .iter()
                .any(|attr| attr.path() == &syn::parse_quote!(adze::leaf))
        });
        let delimiter_json = if let Some(p) = delimited_params {
            Some(gen_field(
                format!("{path}_vec_delimiter"),
                p.field.ty,
                p.field.attrs,
                word_rule,
                out,
                lexical,
            )?)
        } else {
            None
        };

        let repeat_attr = leaf_attrs
            .iter()
            .find(|attr| attr.path() == &syn::parse_quote!(adze::repeat));

        let repeat_params = repeat_attr.and_then(|a| {
            a.parse_args_with(Punctuated::<NameValueExpr, Token![,]>::parse_terminated)
                .ok()
        });

        let repeat_non_empty = repeat_params
            .and_then(|p| {
                p.iter()
                    .find(|param| param.path == "non_empty")
                    .map(|p| p.expr.clone())
            })
            .map(|e| e == syn::parse_quote!(true))
            .unwrap_or(false);

        // Only the producer knows this container belongs to a Vec.
        // Preserve the declaration alongside the physical Tree-sitter rule.
        // Fielded nullable elements retain their distinct occurrence shape.
        let vector = (!field_optional
            && token_separator
            && field_json.get("type").and_then(Value::as_str) == Some("SYMBOL")
            && delimiter_json.as_ref().is_none_or(|(rule, optional)| {
                !optional && rule.get("type").and_then(Value::as_str) == Some("SYMBOL")
            }))
        .then(|| {
            let mut origin = json!({
                "element_field": &element_label,
                "item": field_json.get("name"),
                "delimiter": delimiter_json.as_ref().and_then(|(rule, _)| rule.get("name")),
            });
            if let (true, Some(origin)) = (trailing, origin.as_object_mut()) {
                origin.insert("trailing".into(), json!(true));
            }
            origin
        });

        let field_rule_non_optional = json!({
            "type": "FIELD",
            "name": &element_label,
            "content": field_json
        });

        // The first element of a delimited list must be present: an
        // `Option` element *value* is not an optional first occurrence,
        // otherwise a leading delimiter would be accepted as a blank
        // first element. Later elements keep the optional wrapping.
        let first_field_rule = field_rule_non_optional.clone();
        let field_rule = if field_optional {
            // The occurrence is a field even when its optional value is
            // absent. Keeping FIELD outside CHOICE preserves the zero-width
            // element edge, distinct from an empty whole-repeat sentinel.
            json!({
                "type": "FIELD",
                "name": &element_label,
                "content": {
                    "type": "CHOICE",
                    "members": [{ "type": "BLANK" }, field_json]
                }
            })
        } else {
            field_rule_non_optional
        };

        let mut vec_contents = if let Some((delimiter_json, delimiter_optional)) = delimiter_json {
            let trailing_json = trailing.then(|| delimiter_json.clone());
            let delim_made_optional = if delimiter_optional {
                json!({
                    "type": "CHOICE",
                    "members": [
                        {
                            "type": "BLANK"
                        },
                        delimiter_json
                    ]
                })
            } else {
                delimiter_json
            };

            let mut members = vec![
                first_field_rule,
                json!({
                    "type": "REPEAT",
                    "content": {
                        "type": "SEQ",
                        "members": [
                            delim_made_optional,
                            field_rule,
                        ]
                    }
                }),
            ];
            // Keep the last delimiter inside the list's own rule. After it,
            // the next token tells another element from the end of the list.
            // A delimiter outside would need that choice one token earlier.
            if let Some(delimiter) = trailing_json {
                members.push(json!({
                    "type": "CHOICE",
                    "members": [{ "type": "BLANK" }, delimiter]
                }));
            }
            json!({
                "type": "SEQ",
                "members": members
            })
        } else {
            // Always use REPEAT1 for the rule definition to avoid empty string issues
            // The empty case is handled by wrapping the reference in CHOICE
            json!({
                "type": "REPEAT1",
                "content": field_rule
            })
        };

        // Always create a named rule with REPEAT1 (never empty)
        let contents_ident = format!("{path}_vec_contents");
        if let Some(origin) = vector {
            let contents =
                vec_contents
                    .as_object_mut()
                    .ok_or_else(|| ToolError::GrammarValidation {
                        reason: format!("Expected an object for vector rule '{contents_ident}'"),
                    })?;
            contents.insert("adze_vector".to_owned(), origin);
        }
        // A list directly in a list gets the same rule name, so its rule would
        // contain itself and never end.
        let itself = json!({ "type": "SYMBOL", "name": contents_ident });
        if field_json == itself || field_json.pointer("/members/1") == Some(&itself) {
            return Err(syn::Error::new_spanned(
                &leaf_type,
                "a list cannot hold another list directly. Give the inner list of a `Vec<Vec<...>>` its own struct",
            )
            .into());
        }
        insert_rule(out, contents_ident.clone(), vec_contents)?;

        // Return a reference to the named rule
        // If the Vec can be empty, wrap in CHOICE to make it optional
        let reference = if !repeat_non_empty {
            // Vec can be empty, so make the reference optional
            json!({
                "type": "CHOICE",
                "members": [
                    {
                        "type": "BLANK"
                    },
                    {
                        "type": "SYMBOL",
                        "name": contents_ident,
                    }
                ]
            })
        } else {
            // Vec must have at least one element
            json!({
                "type": "SYMBOL",
                "name": contents_ident,
            })
        };

        Ok((reference, false)) // Never mark as optional since we handle it in the reference
    } else {
        // is_option
        let is_list = field_shape(&inner_type_option) == FieldShape::Vector;
        let (mut field_json, field_optional) =
            gen_field(path, inner_type_option, leaf_attrs, word_rule, out, lexical)?;
        // A list that may be empty has a blank of its own. Beside the blank of
        // the `Option`, no parse could tell `None` from an empty list. Keep the
        // outer one, so that a present list has at least one element.
        if is_list && let Some(list) = field_json.pointer_mut("/members/1").map(Value::take) {
            field_json = list;
        }

        if field_optional {
            return Err(located(
                ToolError::NestedOptionType,
                leaf_type.span(),
                "an `Option` cannot hold another one directly",
                lexical,
            ));
        }

        Ok((field_json, true))
    }
}

/// One precedence annotation on a struct or enum variant. A plain `prec` sets
/// the level without choosing left or right associativity. `prec_dynamic`
/// scores the rule at parse time and leaves the conflict in the table.
struct Precedence {
    kind: &'static str,
    value: i64,
}

impl Precedence {
    fn is_dynamic(&self) -> bool {
        self.kind == "PREC_DYNAMIC"
    }

    fn wrap(&self, content: Value) -> Value {
        json!({
            "type": self.kind,
            "value": self.value,
            "content": content
        })
    }

    fn from_attrs(attrs: &[Attribute]) -> syn::Result<Option<Self>> {
        // Visit every annotation in source order, including repeats of the
        // same kind. Point at the first attribute the author needs to remove.
        let mut annotations = attrs.iter().filter_map(|attr| {
            let (name, kind, description) = if attr.path() == &syn::parse_quote!(adze::prec) {
                ("prec", "PREC", "precedence")
            } else if attr.path() == &syn::parse_quote!(adze::prec_left) {
                ("prec_left", "PREC_LEFT", "left-associative precedence")
            } else if attr.path() == &syn::parse_quote!(adze::prec_right) {
                ("prec_right", "PREC_RIGHT", "right-associative precedence")
            } else if attr.path() == &syn::parse_quote!(adze::prec_dynamic) {
                ("prec_dynamic", "PREC_DYNAMIC", "dynamic precedence")
            } else {
                return None;
            };
            Some((attr, name, kind, description))
        });
        let Some((attr, name, kind, description)) = annotations.next() else {
            return Ok(None);
        };
        if let Some((extra, other, ..)) = annotations.next() {
            let choices = if [name, other].contains(&"prec_dynamic") {
                "prec, prec_left, prec_right, and prec_dynamic"
            } else {
                "prec, prec_left, and prec_right"
            };
            return Err(syn::Error::new(
                extra.span(),
                format!(
                    "only one of {choices} can be specified, but found: {name}, {other}. Keep a single precedence attribute on this rule."
                ),
            ));
        }

        let expr: Expr = attr.parse_args()?;
        if kind == "PREC_DYNAMIC" {
            return Ok(Some(Self {
                kind,
                value: dynamic_score(&expr)?,
            }));
        }
        let Expr::Lit(ExprLit {
            lit: Lit::Int(i), ..
        }) = expr
        else {
            return Err(syn::Error::new(
                expr.span(),
                format!(
                    "Expected integer literal for {description}. Use #[adze::{name}(123)] with zero or a positive integer up to 32767."
                ),
            ));
        };
        let value = i.base10_parse::<u32>().map_err(|e| {
            syn::Error::new(
                i.span(),
                format!("Invalid integer literal for {description}: {e} (must be a valid u32)"),
            )
        })?;
        Ok(Some(Self {
            kind,
            value: i64::from(value),
        }))
    }
}

/// Read a signed score. The native action record stores it in eight bits.
fn dynamic_score(expr: &Expr) -> syn::Result<i64> {
    let (negative, literal) = match expr {
        Expr::Unary(unary) if matches!(unary.op, syn::UnOp::Neg(_)) => (true, &*unary.expr),
        other => (false, other),
    };
    let magnitude = match literal {
        Expr::Lit(ExprLit {
            lit: Lit::Int(value),
            ..
        }) => value.base10_parse::<i64>().ok(),
        _ => None,
    };
    magnitude
        .map(|value| if negative { -value } else { value })
        .filter(|&value| i8::try_from(value).is_ok())
        .ok_or_else(|| {
            syn::Error::new(
                expr.span(),
                "Expected integer literal for dynamic precedence. Use #[adze::prec_dynamic(1)] with a score from -128 to 127.",
            )
        })
}

/// Determine if an enum variant should be inlined directly into the parent enum's CHOICE
/// instead of creating an intermediate symbol.
///
/// Inlining Rules (from ADR-0003):
/// 1. Explicit opt-out: #[adze::no_inline] → do NOT inline
/// 2. Unit variants: → do NOT inline (backward compatibility)
/// 3. Precedence attributes: #[prec], #[prec_left], #[prec_right], #[prec_dynamic] → do NOT inline (backward compatibility)
/// 4. Single-field non-leaf wrapper variants: → do NOT inline (preserves
///    reduce/reduce variant identity)
/// 5. A field plus skipped metadata still needs a named node for extraction.
/// 6. Default: → inline (enables GLR conflict preservation)
fn should_inline_variant(attrs: &[Attribute], fields: &Fields, delegated: Option<&Field>) -> bool {
    // Explicit no_inline and precedence share extraction's wrapper policy.
    if variant_has_explicit_wrapper(attrs) {
        return false;
    }

    // Unit variants never inline (backward compatibility).
    if matches!(fields, Fields::Unit) {
        return false;
    }

    // Rule 4: Single-field non-leaf wrapper variants preserve their own
    // symbol identity. Inlining `Choice::FromA(FromA)` and
    // `Choice::FromB(FromB)` would collapse both alternatives to the same
    // terminal before table generation can preserve the reduce/reduce cell.
    if delegated.is_some() {
        return false;
    }

    // A multi-field constructor with just one parsed child is neither
    // a direct token variant nor a multi-child shape. Inlining erases the
    // constructor identity when extraction unwraps the sole child.
    !(fields.len() > 1 && parsed_field_count(fields) == 1)
}

/// How many declarations may produce a rule of each name: every type, every
/// variant, and the helpers of every field.
fn rule_names(contents: &[Item]) -> ToolResult<HashMap<String, usize>> {
    let mut names = Vec::new();
    let mut add = |path: String, fields: &Fields| -> ToolResult<()> {
        for (index, field) in fields.iter().enumerate() {
            let label = field_label(field)?.unwrap_or_else(|| positional_label(&path, index));
            let helper = format!("{path}_{label}");
            names.push(format!("{helper}_{index}"));
            names.push(format!("{helper}_vec_contents"));
            names.push(format!("{helper}_vec_delimiter"));
            names.push(helper);
        }
        names.push(path);
        Ok(())
    };
    for item in contents {
        match item {
            Item::Struct(item) => add(item.ident.to_string(), &item.fields)?,
            Item::Enum(item) => {
                add(item.ident.to_string(), &Fields::Unit)?;
                for variant in &item.variants {
                    add(format!("{}_{}", item.ident, variant.ident), &variant.fields)?;
                }
            }
            _ => {}
        }
    }
    let mut uses = HashMap::new();
    for name in names {
        *uses.entry(name).or_insert(0) += 1;
    }
    Ok(uses)
}

/// Apply the naming rule that extraction uses, and reject the declarations
/// for which no rule name can work.
fn name_variants(contents: &mut [Item]) -> ToolResult<()> {
    let taken = rule_names(contents)?;
    let tokens = TokenTypes::new(contents);
    for item in contents {
        let Item::Enum(item) = item else { continue };
        if let Some((first, second)) = adze_common::identical_variants(item) {
            let owner = &item.ident;
            return Err(syn::Error::new_spanned(
                &second.ident,
                format!(
                    "`{owner}::{}` and `{owner}::{}` accept exactly the same input, so a parse can never tell them apart. Remove one of them, or give one a different token or field type",
                    first.ident, second.ident
                ),
            )
            .into());
        }
        let before: Vec<_> = item.variants.iter().map(|v| v.attrs.len()).collect();
        adze_common::name_indistinct_variants(item, &tokens);
        for (variant, attrs) in item.variants.iter().zip(before) {
            let rule = format!("{}_{}", item.ident, variant.ident);
            if variant.attrs.len() > attrs && taken.get(&rule).is_some_and(|uses| *uses > 1) {
                return Err(syn::Error::new_spanned(
                    &variant.ident,
                    format!(
                        "`{}::{}` needs its own node named `{rule}`, because its tokens do not tell it apart from another variant with as many fields, but another type, variant or field already uses that name. Rename one of them, or give the variant a token of its own",
                        item.ident, variant.ident
                    ),
                )
                .into());
            }
        }
    }
    Ok(())
}

/// The sole field of a variant that delegates to another rule, with or
/// without a field name. Extraction can already identify a named field by
/// its repeat carrier or its token, so those keep their direct form.
fn single_non_leaf_field<'a>(
    attrs: &[Attribute],
    fields: &'a Fields,
    token_types: &TokenTypes,
) -> Option<&'a Field> {
    let is_leaf = |attrs: &[Attribute]| {
        attrs
            .iter()
            .any(|attr| attr.path() == &syn::parse_quote!(adze::leaf))
    };
    let field = match fields {
        Fields::Unnamed(tuple) if tuple.unnamed.len() == 1 => &tuple.unnamed[0],
        Fields::Named(named) if named.named.len() == 1 => {
            let field = &named.named[0];
            if field_shape(&field.ty) == FieldShape::Vector
                || type_name(&field.ty).is_some_and(|name| token_types.contains(&name))
            {
                return None;
            }
            field
        }
        _ => return None,
    };
    (!is_leaf(attrs) && !is_leaf(&field.attrs)).then_some(field)
}

/// Whether a field always contributes one value, or may be absent or repeated.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldShape {
    Single,
    Optional,
    Vector,
}

fn field_shape(ty: &Type) -> FieldShape {
    let skip_over = HashSet::from(["Spanned", "Box"]);
    if try_extract_inner_type(ty, "Vec", &skip_over).1 {
        FieldShape::Vector
    } else if try_extract_inner_type(ty, "Option", &skip_over).1 {
        FieldShape::Optional
    } else {
        FieldShape::Single
    }
}

/// The declared type a field refers to, inside any `Spanned` or `Box`.
fn type_name(ty: &Type) -> Option<String> {
    match filter_inner_type(ty, &HashSet::from(["Spanned", "Box"])) {
        Type::Path(p) if p.path.segments.len() == 1 => Some(p.path.segments[0].ident.to_string()),
        _ => None,
    }
}

/// Refuse a container that names no inner type, such as `Vec<>` or `Box<'a>`.
///
/// Rust parses these. The type helpers return them unchanged, so a field with
/// a matcher would otherwise be read as a plain token.
fn check_container_inner_type(mut ty: &Type) -> ToolResult<()> {
    loop {
        let path = match ty {
            Type::Paren(inner) => {
                ty = &inner.elem;
                continue;
            }
            Type::Group(inner) => {
                ty = &inner.elem;
                continue;
            }
            Type::Path(path) => path,
            _ => return Ok(()),
        };
        let Some(segment) = path.path.segments.last() else {
            return Ok(());
        };
        let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
            return Ok(());
        };
        // `r#Vec` names the same type as `Vec`.
        let name = segment.ident.unraw();
        if !["Vec", "Option", "Box", "Spanned"]
            .iter()
            .any(|container| name == container)
        {
            return Ok(());
        }
        let Some(syn::GenericArgument::Type(inner)) = arguments.args.first() else {
            return Err(syn::Error::new(
                segment.ident.span(),
                format!("`{name}` needs an inner type here, such as `{name}<Expression>`"),
            )
            .into());
        };
        ty = inner;
    }
}

/// Refuse `#[adze::r#leaf]`, `#[::adze::leaf]` and the like. Attributes are
/// matched by their plain spelling, so the others would be ignored.
fn check_attribute_spelling<'a>(attrs: impl IntoIterator<Item = &'a Attribute>) -> syn::Result<()> {
    for attr in attrs {
        let segments = &attr.path().segments;
        if segments.len() != 2
            || segments
                .first()
                .is_none_or(|first| first.ident.unraw() != "adze")
        {
            continue;
        }
        if let Some(colons) = attr.path().leading_colon {
            return Err(syn::Error::new_spanned(
                colons,
                "remove the leading `::`. Write this attribute as `#[adze::...]`",
            ));
        }
        if let Some(raw) = segments
            .iter()
            .find(|segment| segment.ident != segment.ident.unraw())
        {
            let plain = raw.ident.unraw();
            return Err(syn::Error::new(
                raw.ident.span(),
                format!("write `{plain}` instead of `r#{plain}` in this attribute"),
            ));
        }
    }
    Ok(())
}

/// Check a field's attributes and containers, and those of a delimiter nested
/// in its attributes.
fn check_field(field: &syn::Field) -> ToolResult<()> {
    check_attribute_spelling(&field.attrs)?;
    check_container_inner_type(&field.ty)?;
    for delimiter in delimiter_fields(&field.attrs) {
        check_field(&delimiter?.field)?;
    }
    Ok(())
}

fn gen_struct_or_variant(
    path: String,
    attrs: Vec<Attribute>,
    mut fields: Fields,
    out: &mut Map<String, Value>,
    word_rule: &mut Option<String>,
    inline: bool, // If true, return rule instead of inserting into out
    lexical: &mut LexicalExpansion,
) -> ToolResult<Option<Value>> {
    // Single-token rules return early below, so validate their annotations too.
    let precedence = Precedence::from_attrs(&attrs)?;
    check_attribute_spelling(&attrs)?;
    for field in fields.iter().filter(|field| !is_skipped_field(field)) {
        check_field(field)?;
    }

    // Check if this is a single-leaf variant (enum variant with a single leaf field)
    // A skipped field consumes no token, even if a matcher is declared for it.
    if let Fields::Unnamed(fields_unnamed) = &mut fields
        && fields_unnamed.unnamed.len() == 1
        && !fields_unnamed.unnamed.iter().any(is_skipped_field)
    {
        // A list or optional field is not the token itself. It takes the
        // matcher from here and is then lowered like any other field.
        let container = sole_token_container(&fields_unnamed.unnamed, &attrs).is_some();
        let field = &mut fields_unnamed.unnamed[0];
        // As in macro expansion the field annotation takes precedence.
        // Preserve the outer attribute's span for gen_field when only a
        // conversion was specified and the grammar type must be resolved.
        let is_leaf = |attr: &Attribute| attr.path() == &syn::parse_quote!(adze::leaf);
        if !field.attrs.iter().any(is_leaf)
            && let Some(outer) = attrs.iter().find(|attr| is_leaf(attr))
        {
            field.attrs.push(outer.clone());
        }
        // A level cannot group a single token, but a score still counts.
        let score = precedence.as_ref().filter(|p| p.is_dynamic());
        let named_leaf = |leaf: Value| match score {
            Some(score) => score.wrap(leaf),
            None => leaf,
        };
        let inline_leaf = |leaf: Value| -> ToolResult<Option<Value>> {
            let label = declared_field_name(&field.attrs)?;
            Ok(Some(match label {
                Some(name) => json!({"type": "FIELD", "name": name, "content": leaf}),
                None => leaf,
            }))
        };
        // The leaf attribute may be on the field or on the variant itself
        // (e.g. `#[adze::leaf(text = "true")] Literal(bool)`); both declare
        // the variant's single token.
        if !container && let Some(params) = leaf_parameters(&field.attrs, &mut lexical.validation)?
        {
            if let Some(pattern) = params
                .iter()
                .find(|param| param.path == "pattern")
                .map(|p| p.expr.clone())
            {
                if let Expr::Lit(ExprLit {
                    lit: Lit::Str(s), ..
                }) = pattern
                {
                    // For single-leaf variants with pattern
                    let pattern_rule = json!({
                        "type": "PATTERN",
                        "value": s.value(),
                    });

                    // The word token is named by its rule. An inline leaf has
                    // none, so it gets one beside the choice that holds it.
                    let word = is_word(&field.attrs);
                    if word {
                        declare_word(word_rule, &path, &field.attrs, lexical)?;
                    }
                    if inline {
                        if word {
                            insert_rule(out, path.clone(), pattern_rule.clone())?;
                            record_wrapper_token_relation(
                                lexical,
                                &path,
                                &hidden_pattern_token_name(&s.value()),
                            );
                        }
                        return inline_leaf(pattern_rule);
                    } else {
                        // Not inline: create named rule
                        insert_rule(out, path.clone(), named_leaf(pattern_rule))?;
                        record_wrapper_token_relation(
                            lexical,
                            &path,
                            &hidden_pattern_token_name(&s.value()),
                        );
                        return Ok(None);
                    }
                }
            } else if let Some(Expr::Lit(ExprLit {
                lit: Lit::Str(s), ..
            })) = params
                .iter()
                .find(|param| param.path == "text")
                .map(|p| p.expr.clone())
            {
                // For single-leaf variants with text
                let string_rule = json!({
                    "type": "STRING",
                    "value": s.value(),
                });

                if inline {
                    return inline_leaf(string_rule);
                } else {
                    // Not inline: create named rule
                    insert_rule(out, path.clone(), named_leaf(string_rule))?;
                    record_wrapper_token_relation(lexical, &path, &s.value());
                    return Ok(None);
                }
            }
        }
    }

    // A score never compares an operator token, so scored fields keep their
    // usual optional, repeated and named forms.
    let has_precedence = precedence.as_ref().is_some_and(|p| !p.is_dynamic());

    fn gen_field_optional(
        path: &str,
        field: &Field,
        symbol_ident: &str,
        field_name: String,
        word_rule: &mut Option<String>,
        out: &mut Map<String, Value>,
        lexical: &mut LexicalExpansion,
    ) -> ToolResult<Value> {
        let (field_contents, is_option) = gen_field(
            format!("{path}_{symbol_ident}"),
            field.ty.clone(),
            field.attrs.clone(),
            word_rule,
            out,
            lexical,
        )?;

        let core = json!({
            "type": "FIELD",
            "name": field_name,
            "content": field_contents
        });

        Ok(if is_option {
            json!({
                "type": "CHOICE",
                "members": [
                    {
                        "type": "BLANK"
                    },
                    core
                ]
            })
        } else {
            core
        })
    }

    let helpers = generated_field_helpers(&path, &fields, has_precedence)?;
    let children = fields
        .iter()
        .enumerate()
        .filter_map(|(i, field)| {
            if is_skipped_field(field) {
                None
            } else {
                let field_name = match declared_field_name(&field.attrs) {
                    Ok(name) => name,
                    Err(err) => return Some(Err(err.into())),
                };

                // Try to inline operator fields for precedence (only if this variant has
                // precedence). An optional or repeated token is not one mandatory
                // terminal. It needs the carrier that records its absence or count.
                let inlined_operator =
                    if has_precedence && field_shape(&field.ty) == FieldShape::Single {
                        let params = match leaf_parameters(&field.attrs, &mut lexical.validation) {
                            Ok(params) => params,
                            Err(err) => return Some(Err(err)),
                        };
                        params.and_then(|params| {
                            let text = params.iter().find(|param| param.path == "text")?;
                            if let Expr::Lit(ExprLit {
                                lit: Lit::Str(s), ..
                            }) = &text.expr
                            {
                                let value = s.value();
                                if value.len() <= 2 {
                                    return Some(json!({ "type": "STRING", "value": value }));
                                }
                            }
                            None
                        })
                    } else {
                        None
                    };

                let ident_str = field_name.unwrap_or_else(|| {
                    field
                        .ident
                        .as_ref()
                        .map(|name| name.unraw().to_string())
                        .unwrap_or_else(|| {
                            // Generate a deterministic name based on the path and field index
                            // This ensures consistent naming across builds
                            positional_label(&path, i)
                        })
                });

                // The label tells extraction which slot the token fills. Without
                // it, the search for a value goes on to a later field.
                if let Some(operator) = inlined_operator {
                    Some(Ok(json!({
                        "type": "FIELD",
                        "name": ident_str,
                        "content": operator
                    })))
                } else {
                    // A repeated label keeps its FIELD name on every
                    // occurrence but needs its own helper symbol, selected by
                    // the constructor position so neither definition replaces
                    // the other in `out`.
                    let symbol_ident = helpers.get(&i).unwrap_or(&ident_str).clone();

                    // Only #[adze::skip] removes a field. Dropping an error
                    // here would generate a different, shorter production.
                    Some(gen_field_optional(
                        &path,
                        field,
                        &symbol_ident,
                        ident_str,
                        word_rule,
                        out,
                        lexical,
                    ))
                }
            }
        })
        .collect::<ToolResult<Vec<_>>>()?;

    let base_rule = match fields {
        Fields::Unit => {
            let dummy_field = Field {
                attrs: attrs.clone(),
                vis: Visibility::Inherited,
                mutability: FieldMutability::None,
                ident: None,
                colon_token: None,
                ty: Type::Tuple(TypeTuple {
                    paren_token: Default::default(),
                    elems: Punctuated::new(),
                }),
            };
            gen_field_optional(
                &path,
                &dummy_field,
                "unit",
                "unit".to_owned(),
                word_rule,
                out,
                lexical,
            )?
        }
        _ => {
            // If all children are optional, we need at least one to be present
            // to avoid the EmptyString error
            if children.is_empty() {
                lexical.validation = Some(ToolError::StructHasNoFields { name: path });
                return Err(syn::Error::new(
                    fields.span(),
                    "a grammar rule needs at least one field to read from the input",
                )
                .into());
            } else if children.len() == 1 {
                // Single field - use it directly
                children.into_iter().next().unwrap()
            } else {
                json!({
                    "type": "SEQ",
                    "members": children
                })
            }
        }
    };

    // Check if this rule could be empty (single optional field)
    let potentially_empty = match &base_rule {
        Value::Object(obj) => {
            obj.get("type").and_then(|t| t.as_str()) == Some("FIELD")
                && obj
                    .get("content")
                    .and_then(|c| c.as_object())
                    .map(|c| {
                        c.get("type").and_then(|t| t.as_str()) == Some("CHOICE")
                            && c.get("members")
                                .and_then(|m| m.as_array())
                                .map(|m| {
                                    m.iter().any(|member| {
                                        member
                                            .as_object()
                                            .and_then(|o| o.get("type"))
                                            .and_then(|t| t.as_str())
                                            == Some("BLANK")
                                    })
                                })
                                .unwrap_or(false)
                    })
                    .unwrap_or(false)
        }
        _ => false,
    };

    if potentially_empty {
        debug_trace!(
            "Warning: Rule '{}' can match empty input. Tree-sitter requires all named rules to match at least one character. Consider adding at least one required field or using 'non_empty = true' for Vec fields.",
            path
        );
    }

    let rule = match precedence {
        Some(prec) => prec.wrap(base_rule),
        None => base_rule,
    };

    // If inlining, return the rule directly instead of inserting into map
    if inline {
        Ok(Some(rule))
    } else {
        insert_rule(out, path, rule)?;
        Ok(None) // Return None for non-single-leaf variants
    }
}

// syn strips a leading BOM and shebang while keeping source line numbers.
// Compare at the reported line and character column, including for CRLF.
fn source_at(source: &str, line: usize, column: usize) -> Option<&str> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let rest = source.splitn(line, '\n').nth(line.checked_sub(1)?)?;
    let (offset, _) = rest
        .char_indices()
        .take_while(|(_, c)| *c != '\n')
        .nth(column)?;
    rest.get(offset..)
}

// The inliner preserves spans, but they do not carry their source
// path. Only on an error, match the entire declaration against the
// files loaded by that same resolver. A repeated token is not sufficient.
fn declaration_source(
    root: &std::path::Path,
    declaration: proc_macro2::Span,
) -> Option<std::path::PathBuf> {
    let text = declaration.source_text().filter(|text| !text.is_empty())?;
    let start = declaration.start();
    let mut matches = std::collections::BTreeSet::new();
    syn_inline_mod::InlinerBuilder::default()
        .inline_with_callback(root, |path, src| {
            if source_at(&src, start.line, start.column).is_some_and(|tail| tail.starts_with(&text))
            {
                matches.insert(path.to_owned());
            }
        })
        .ok()?;
    let mut files = matches.into_iter();
    let file = files.next()?;
    files.next().is_none().then_some(file)
}

fn declaration_error(
    error: ToolError,
    root: Option<&std::path::Path>,
    declaration: proc_macro2::Span,
    fields: &Fields,
    owner: std::fmt::Arguments<'_>,
) -> ToolError {
    let ToolError::SynError { syn_error } = &error else {
        return error;
    };
    let span = syn_error.span();
    let offset = span.byte_range().start;
    if declaration.join(span).is_none() || !declaration.byte_range().contains(&offset) {
        return error;
    }
    let field = fields
        .iter()
        .find(|field| field.span().byte_range().contains(&offset))
        .and_then(|field| field.ident.as_ref());
    let message = match field {
        Some(name) => format!("{owner}, field `{name}`: {syn_error}"),
        None => format!("{owner}: {syn_error}"),
    };
    let Some(file) = root.and_then(|root| declaration_source(root, declaration)) else {
        return syn::Error::new(span, message).into();
    };
    let start = span.start();
    syn::Error::new(
        span,
        format!(
            "{}:{}:{}: {message}",
            file.display(),
            start.line,
            start.column + 1
        ),
    )
    .into()
}

fn matching_literals<'a>(
    attrs: &[Attribute],
    pattern: &'a str,
) -> impl Iterator<Item = proc_macro2::Span> + use<'a> {
    leaf_parameters(attrs, &mut None)
        .ok()
        .flatten()
        .into_iter()
        .flatten()
        .filter_map(move |param| {
            if (param.path == "pattern" || param.path == "text")
                && let Expr::Lit(ExprLit {
                    lit: Lit::Str(s), ..
                }) = param.expr
                && s.value() == pattern
            {
                return Some(s.span());
            }
            None
        })
}

// Lookup is error-only. A token may be shared by several leaves after
// lowering, so a pattern alone cannot select one of multiple declarations.
pub(crate) fn pattern_location<'a>(
    module: &'a ItemMod,
    root: Option<&std::path::Path>,
    grammar: &str,
    pattern: &str,
) -> Option<ToolError> {
    let (_, items) = module.content.as_ref()?;
    let mut site = None;
    let mut visit =
        |declaration, attrs: &[Attribute], fields: &'a Fields, owner: std::fmt::Arguments<'_>| {
            for attrs in
                std::iter::once(attrs).chain(fields.iter().map(|field| field.attrs.as_slice()))
            {
                // A delimiter can itself be a delimited vector. Include
                // every nested leaf before deciding whether a match is unique.
                let nested = |attrs: &[Attribute]| delimiter_field(attrs).ok().flatten();
                let delimiters = std::iter::successors(nested(attrs), |d| nested(&d.field.attrs));
                for span in matching_literals(attrs, pattern)
                    .chain(delimiters.flat_map(|d| matching_literals(&d.field.attrs, pattern)))
                {
                    if site.is_some() {
                        return None;
                    }
                    site = Some((span, declaration, fields, owner.to_string()));
                }
            }
            Some(())
        };
    for item in items {
        match item {
            Item::Struct(s) => visit(s.span(), &s.attrs, &s.fields, format_args!("`{}`", s.ident))?,
            Item::Enum(e) => {
                for v in &e.variants {
                    visit(
                        v.span(),
                        &v.attrs,
                        &v.fields,
                        format_args!("`{}::{}`", e.ident, v.ident),
                    )?;
                }
            }
            _ => {}
        }
    }
    let (span, declaration, fields, owner) = site?;
    Some(declaration_error(
        syn::Error::new(span, "literal in #[adze::leaf]").into(),
        root,
        declaration,
        fields,
        format_args!("grammar `{grammar}`, {owner}"),
    ))
}

/// The declaration of the scanner token `name`.
pub(crate) fn external_location(
    module: &ItemMod,
    root: Option<&std::path::Path>,
    grammar: &str,
    name: &str,
) -> Option<ToolError> {
    marked_location(
        module,
        root,
        grammar,
        name,
        &syn::parse_quote!(adze::external),
        "a token of the external scanner cannot have a rule of the same name",
    )
}

/// The declaration of the skipped type `name`.
pub(crate) fn extra_location(
    module: &ItemMod,
    root: Option<&std::path::Path>,
    grammar: &str,
    name: &str,
) -> Option<ToolError> {
    marked_location(
        module,
        root,
        grammar,
        name,
        &syn::parse_quote!(adze::extra),
        "a type marked `#[adze::extra]` must read exactly one token",
    )
}

/// The struct or enum `name` that has the attribute `mark`.
fn marked_location(
    module: &ItemMod,
    root: Option<&std::path::Path>,
    grammar: &str,
    name: &str,
    mark: &syn::Path,
    message: &str,
) -> Option<ToolError> {
    let (_, items) = module.content.as_ref()?;
    let (ident, declaration) = items.iter().find_map(|item| {
        let (ident, attrs) = match item {
            Item::Struct(item) => (&item.ident, &item.attrs),
            Item::Enum(item) => (&item.ident, &item.attrs),
            _ => return None,
        };
        (ident == name && attrs.iter().any(|attr| attr.path() == mark))
            .then(|| (ident, item.span()))
    })?;
    Some(declaration_error(
        syn::Error::new(ident.span(), message).into(),
        root,
        declaration,
        &Fields::Unit,
        format_args!("grammar `{grammar}`, `{name}`"),
    ))
}

/// The only `#[adze::word]` of the module. With several of them, some have no
/// effect, and the error does not say which one does.
pub(crate) fn word_location(
    module: &ItemMod,
    root: Option<&std::path::Path>,
    grammar: &str,
) -> Option<ToolError> {
    let mut found = Vec::new();
    let mut visit = |declaration, attrs: &[Attribute], fields: &Fields, owner: String| {
        let nested = fields.iter().flat_map(|field| &field.attrs);
        for attr in attrs.iter().chain(nested).filter(|attr| is_word_attr(attr)) {
            found.push((attr.span(), declaration, fields.clone(), owner.clone()));
        }
    };
    let (_, items) = module.content.as_ref()?;
    for item in items {
        match item {
            Item::Struct(s) => visit(s.span(), &s.attrs, &s.fields, format!("`{}`", s.ident)),
            Item::Enum(e) => {
                for v in &e.variants {
                    let owner = format!("`{}::{}`", e.ident, v.ident);
                    visit(v.span(), &v.attrs, &v.fields, owner);
                }
            }
            _ => {}
        }
    }
    let (span, declaration, fields, owner) = found.pop().filter(|_| found.is_empty())?;
    Some(declaration_error(
        syn::Error::new(
            span,
            "`#[adze::word]` must be on a type or field with one `text` or `pattern`",
        )
        .into(),
        root,
        declaration,
        &fields,
        format_args!("grammar `{grammar}`, {owner}"),
    ))
}

/// The first precedence attribute with this level. The C generator accepts
/// levels that the Rust tables cannot hold, so only the Rust builder asks.
pub(crate) fn level_location(
    module: &ItemMod,
    root: Option<&std::path::Path>,
    grammar: &str,
    level: i64,
) -> Option<ToolError> {
    let find = |attrs: &[Attribute]| {
        attrs.iter().find_map(|attr| {
            Precedence::from_attrs(std::slice::from_ref(attr))
                .ok()
                .flatten()
                .filter(|found| !found.is_dynamic() && found.value == level)?;
            Some(attr.span())
        })
    };
    let (_, items) = module.content.as_ref()?;
    let (span, declaration, owner) = items.iter().find_map(|item| match item {
        Item::Struct(s) => Some((find(&s.attrs)?, s.span(), format!("`{}`", s.ident))),
        Item::Enum(e) => e.variants.iter().find_map(|v| {
            let owner = format!("`{}::{}`", e.ident, v.ident);
            Some((find(&v.attrs)?, v.span(), owner))
        }),
        _ => None,
    })?;
    Some(declaration_error(
        syn::Error::new(span, "this level is too large").into(),
        root,
        declaration,
        &Fields::Unit,
        format_args!("grammar `{grammar}`, {owner}"),
    ))
}

#[cfg(test)]
pub fn generate_grammar(module: &ItemMod) -> ToolResult<Value> {
    generate_grammar_from(module, None).map_err(|e| e.source)
}

pub(crate) fn generate_grammar_from(
    module: &ItemMod,
    root_file: Option<&std::path::Path>,
) -> std::result::Result<Value, crate::ExpansionError> {
    let mut lexical = LexicalExpansion::default();
    expand_module(module, root_file, &mut lexical).map_err(|error| {
        match (error, lexical.validation) {
            (ToolError::SynError { syn_error }, Some(source)) => crate::ExpansionError {
                source,
                location: Some(Box::new(syn_error)),
            },
            (source, _) => crate::ExpansionError {
                source,
                location: None,
            },
        }
    })
}

fn expand_module(
    module: &ItemMod,
    root_file: Option<&std::path::Path>,
    lexical: &mut LexicalExpansion,
) -> ToolResult<Value> {
    let mut rules_map = Map::new();
    // for some reason, source_file must be the first key for things to work
    // We'll insert it after we find the root type

    let mut extras_list = vec![];
    let mut externals_list = vec![];
    let mut rust_scanner = None;
    let mut conflicts_list = vec![];

    let grammar_name = module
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
                    Some(checks::grammar_name(&s).map(|()| s.value()))
                } else {
                    Some(Err(syn::Error::new_spanned(
                        a,
                        "Expected string literal for grammar name; write `#[adze::grammar(\"my_grammar\")]`",
                    )))
                }
            } else {
                None
            }
        })
        .transpose()
        .map_err(|error| {
            declaration_error(
                error.into(),
                root_file,
                module.span(),
                &Fields::Unit,
                format_args!("grammar module `{}`", module.ident),
            )
        })?
        .ok_or_else(|| {
            syn::Error::new_spanned(
                module,
                "Each grammar must have a name; annotate the module with `#[adze::grammar(\"my_grammar\")]`",
            )
        })?;

    let (_, contents) = module.content.as_ref().ok_or_else(|| {
        syn::Error::new_spanned(
            module,
            "Expected the module to have inline contents (`mod my_module { .. }` syntax)",
        )
    })?;
    let mut contents = contents.clone();
    name_variants(&mut contents)?;
    let contents = &contents;

    checks::declarations(contents, &grammar_name, root_file)?;

    lexical.declared_types = Some(
        contents
            .iter()
            .filter_map(|item| match item {
                Item::Enum(ItemEnum { ident, .. }) | Item::Struct(ItemStruct { ident, .. }) => {
                    Some(ident.to_string())
                }
                _ => None,
            })
            .collect(),
    );

    lexical.token_types = TokenTypes::new(contents);

    let mut root = None;
    for item in contents {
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
                return Err(declaration_error(
                    syn::Error::new_spanned(language, message).into(),
                    root_file,
                    item.span(),
                    &Fields::Unit,
                    format_args!("grammar `{grammar_name}`, `{ident}`"),
                ));
            }
            root = Some(ident);
        }
    }
    let root_type = root
        .ok_or_else(|| {
            declaration_error(
                syn::Error::new(
                    module.ident.span(),
                    "Each parser must have the root type annotated with `#[adze::language]`; add `#[adze::language]` to the enum or struct that is the parse entry point",
                )
                .into(),
                root_file,
                module.span(),
                &Fields::Unit,
                format_args!("grammar `{grammar_name}`"),
            )
        })?
        .to_string();

    // Insert source_file rule that references the root type
    rules_map.insert(
        "source_file".to_string(),
        json!({
            "type": "SYMBOL",
            "name": root_type.to_string()
        }),
    );

    // Optionally locate the rule annotated with `#[adze::word]`.
    let mut word_rule = None;
    let mut variant_bindings = Vec::new();
    for c in contents.iter() {
        let (symbol, attrs) = match c {
            Item::Enum(e) => {
                let mut members: Vec<Value> = vec![];
                let mut wrapper_conflict_set = vec![];
                let mut variant_leaves = HashMap::new();

                for v in e.variants.iter() {
                    let variant_path = format!("{}_{}", e.ident, v.ident);

                    // Determine if this variant should be inlined (ADR-0003)
                    let delegated =
                        single_non_leaf_field(&v.attrs, &v.fields, &lexical.token_types).filter(
                            |field| {
                                // The wrapper of a named field must not replace a
                                // declared type that has the same rule name.
                                field.ident.is_none()
                                    || !lexical
                                        .declared_types
                                        .as_ref()
                                        .is_some_and(|declared| declared.contains(&variant_path))
                            },
                        );
                    let inline = should_inline_variant(&v.attrs, &v.fields, delegated);
                    if !inline && let Some(field) = delegated {
                        // A list or optional field names no rule itself.
                        let rule = type_name(&field.ty)
                            .filter(|_| field_shape(&field.ty) == FieldShape::Single);
                        wrapper_conflict_set.push(rule.unwrap_or_else(|| variant_path.clone()));
                    }

                    // `word` can be on a variant beside its `leaf`.
                    let mut fields = v.fields.clone();
                    if let Some(word) = v.attrs.iter().find(|attr| is_word_attr(attr))
                        && fields.len() == 1
                        && let Some(field) = fields.iter_mut().next()
                        && !is_word(&field.attrs)
                    {
                        field.attrs.push(word.clone());
                    }

                    let first_new_wrapper = lexical.wrappers.len();
                    let inline_rule = gen_struct_or_variant(
                        variant_path.clone(),
                        v.attrs.clone(),
                        fields,
                        &mut rules_map,
                        &mut word_rule,
                        inline, // Pass inline flag
                        lexical,
                    )
                    .map_err(|error| {
                        declaration_error(
                            located_at(&v.ident, error, lexical),
                            root_file,
                            v.span(),
                            &v.fields,
                            format_args!("grammar `{grammar_name}`, `{}::{}`", e.ident, v.ident),
                        )
                    })?;

                    // Add to CHOICE members
                    let variant_member = if let Some(rule) = inline_rule {
                        // Variant was inlined - use the rule directly
                        rule
                    } else {
                        // Variant created intermediate symbol - reference it
                        json!({
                            "type": "SYMBOL",
                            "name": variant_path.clone()
                        })
                    };

                    if let Some((field, wrapper, token)) =
                        variant_leaf_binding(v, &variant_member, lexical, first_new_wrapper)
                    {
                        variant_leaves
                            .entry((field.to_owned(), token.to_owned()))
                            .or_insert_with(Vec::new)
                            .push(wrapper.to_owned());
                    }
                    members.push(variant_member);
                }

                if !variant_leaves.is_empty() {
                    variant_bindings.push((e.ident.to_string(), variant_leaves));
                }
                if wrapper_conflict_set.len() > 1 {
                    conflicts_list.push(json!(wrapper_conflict_set));
                }

                // For precedence to work correctly with the LR algorithm,
                // we need the CHOICE to be visible. This allows the parser to see
                // the operators directly and generate proper shift/reduce conflicts.

                let rule = json!({
                    "type": "CHOICE",
                    "members": members
                });

                // Insert the CHOICE rule directly (no hidden indirection)
                insert_rule(&mut rules_map, e.ident.to_string(), rule).map_err(|error| {
                    declaration_error(
                        located_at(&e.ident, error, lexical),
                        root_file,
                        e.span(),
                        &Fields::Unit,
                        format_args!("grammar `{grammar_name}`, `{}`", e.ident),
                    )
                })?;

                (e.ident.to_string(), e.attrs.clone())
            }

            Item::Struct(s) => {
                // Check if this is an external token first
                let is_external = s
                    .attrs
                    .iter()
                    .any(|a| a.path() == &syn::parse_quote!(adze::external));

                // Check if this is an extra token
                let is_extra = s
                    .attrs
                    .iter()
                    .any(|a| a.path() == &syn::parse_quote!(adze::extra));

                // Check if this is the word token
                if is_word(&s.attrs) {
                    declare_word(&mut word_rule, &s.ident.to_string(), &s.attrs, lexical).map_err(
                        |error| {
                            declaration_error(
                                error,
                                root_file,
                                s.span(),
                                &Fields::Unit,
                                format_args!("grammar `{grammar_name}`, `{}`", s.ident),
                            )
                        },
                    )?;
                }

                // Generate rules for non-external structs AND extra structs (even if they're not referenced)
                if !is_external || (is_extra && !s.fields.is_empty()) {
                    gen_struct_or_variant(
                        s.ident.to_string(),
                        s.attrs.clone(),
                        s.fields.clone(),
                        &mut rules_map,
                        &mut word_rule,
                        false, // Structs are never inlined (only enum variants can be inlined)
                        lexical,
                    )
                    .map_err(|error| {
                        declaration_error(
                            located_at(&s.ident, error, lexical),
                            root_file,
                            s.span(),
                            &s.fields,
                            format_args!("grammar `{grammar_name}`, `{}`", s.ident),
                        )
                    })?;
                }

                (s.ident.to_string(), s.attrs.clone())
            }

            Item::Type(alias)
                if alias
                    .attrs
                    .iter()
                    .any(|a| a.path() == &syn::parse_quote!(adze::external_scanner)) =>
            {
                rust_scanner = Some(alias.ident.to_string());
                continue;
            }

            _ => continue,
        };

        if attrs
            .iter()
            .any(|a| a.path() == &syn::parse_quote!(adze::extra))
        {
            // For extras, we want to reference the generated rule directly
            // The Whitespace struct generates a rule like "Whitespace" which contains the pattern
            extras_list.push(json!({
                "type": "SYMBOL",
                "name": symbol
            }));
        }

        if attrs
            .iter()
            .any(|a| a.path() == &syn::parse_quote!(adze::external))
        {
            externals_list.push(json!({
                "type": "SYMBOL",
                "name": symbol
            }));
        }
    }

    checks::root_can_finish(&rules_map, &root_type, contents, &grammar_name, root_file)?;

    // A third arm may refer to a terminal type declared after the enum.
    // Resolve every choice against the complete, unmodified matcher map
    // before turning any of its bindings into syntax wrappers.
    check_trailing_elements(&lexical.trailing_elements, &rules_map).map_err(|error| {
        let offset = error.span().byte_range().start;
        let owner = contents
            .iter()
            .find(|item| item.span().byte_range().contains(&offset));
        let (ident, fields) = match owner {
            Some(Item::Struct(item)) => (&item.ident, &item.fields),
            Some(Item::Enum(item)) => (&item.ident, &Fields::Unit),
            _ => return error.into(),
        };
        declaration_error(
            error.into(),
            root_file,
            owner.span(),
            fields,
            format_args!("grammar `{grammar_name}`, `{ident}`"),
        )
    })?;

    for (choice, bindings) in &variant_bindings {
        if let Some(members) = rules_map
            .get(choice)
            .and_then(|rule| rule.get("members"))
            .and_then(Value::as_array)
        {
            variant_leaf_conflicts(choice, members, &rules_map, bindings, &mut conflicts_list);
        }
    }
    for (_, bindings) in variant_bindings {
        preserve_variant_fields(bindings, &mut rules_map, word_rule.as_deref());
    }

    // An external token that no rule names can only appear between other
    // tokens, so it is an extra. A rule that names one requires it, as an
    // indentation grammar does for its block markers.
    for external in &externals_list {
        if !extras_list.contains(external)
            && !rules_map.values().any(|rule| mentions(rule, external))
        {
            extras_list.push(external.clone());
        }
    }

    let mut grammar = json!({
        "name": grammar_name,
        "start_symbol": root_type,
        "document_start_symbol": "source_file",
        "word": word_rule,
        "rules": rules_map,
        "extras": extras_list
    });

    if !lexical.wrappers.is_empty() {
        let relations_json: Map<String, Value> = std::mem::take(&mut lexical.wrappers)
            .into_iter()
            .map(|(wrapper, token)| (wrapper, Value::String(token)))
            .collect();
        grammar.as_object_mut().unwrap().insert(
            "wrapper_token_relations".to_string(),
            Value::Object(relations_json),
        );
    }

    if let (Some(scanner), Some(entries)) = (rust_scanner, grammar.as_object_mut()) {
        entries.insert(RUST_SCANNER_KEY.to_string(), json!(scanner));
    }

    // Only include externals if there are any
    if !externals_list.is_empty() {
        grammar
            .as_object_mut()
            .unwrap()
            .insert("externals".to_string(), json!(externals_list));
    }

    // A conflict names rules. A variant that holds an external token directly
    // has no rule of its own to reduce.
    for conflict in &mut conflicts_list {
        if let Some(names) = conflict.as_array_mut() {
            names.retain(|name| externals_list.iter().all(|token| token["name"] != *name));
        }
    }
    conflicts_list.retain(|conflict| conflict.as_array().is_some_and(|names| names.len() > 1));

    // Only include conflicts if generated wrapper variants need them.
    if !conflicts_list.is_empty() {
        grammar
            .as_object_mut()
            .unwrap()
            .insert("conflicts".to_string(), json!(conflicts_list));
    }

    Ok(grammar)
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::generate_grammar;
    use crate::error::ToolError;

    fn expect_syn_error(module: &syn::ItemMod, needle: &str) {
        match generate_grammar(module) {
            Err(ToolError::SynError { syn_error }) => assert!(
                syn_error.to_string().contains(needle),
                "unexpected error message: {syn_error}"
            ),
            Err(other) => panic!("expected a spanned syntax error, got: {other}"),
            Ok(_) => panic!("malformed grammar unexpectedly expanded without error"),
        }
    }

    #[test]
    fn test_field_type_missing_from_the_module_is_refused_through_every_wrapper() {
        // Direct, optional, repeated, boxed and spanned references all name
        // a grammar type. None of these is declared in the module.
        for field in [
            quote::quote!(pub backoff: MissingType),
            quote::quote!(pub backoff: Option<MissingType>),
            quote::quote!(pub backoff: Vec<MissingType>),
            quote::quote!(pub backoff: Option<Box<MissingType>>),
            quote::quote!(pub backoff: Vec<adze::Spanned<MissingType>>),
        ] {
            let module: syn::ItemMod = parse_quote! {
                #[adze::grammar("policy")]
                mod grammar {
                    #[adze::language]
                    pub struct Policy {
                        #[adze::leaf(text = "retry")]
                        _keyword: (),
                        #field,
                    }
                }
            };
            match generate_grammar(&module) {
                Err(ToolError::SynError { syn_error }) => {
                    let message = syn_error.to_string();
                    assert!(
                        message.contains("`MissingType` is not declared as a struct or enum in this grammar module"),
                        "{message}"
                    );
                }
                Err(other) => panic!("expected a located error, got: {other}"),
                Ok(_) => panic!("undeclared type expanded for {field}"),
            }
        }
    }

    #[test]
    fn test_enum_variant_type_missing_from_the_module_is_refused() {
        let module: syn::ItemMod = parse_quote! {
            #[adze::grammar("policy")]
            mod grammar {
                #[adze::language]
                pub enum Value {
                    Known(Known),
                    Other(Box<Elsewhere>),
                }
                pub struct Known {
                    #[adze::leaf(text = "known")]
                    _keyword: (),
                }
            }
        };
        expect_syn_error(
            &module,
            "`Elsewhere` is not declared as a struct or enum in this grammar module",
        );
    }

    #[test]
    fn test_named_field_wrapper_never_replaces_a_declared_type() {
        let item: syn::Item = parse_quote! {
            #[adze::language]
            pub enum Item {
                Pair { inner: Item_Pair },
                X(#[adze::leaf(text = "x")] ()),
            }
        };
        let pair: syn::Item = parse_quote! {
            pub struct Item_Pair {
                #[adze::leaf(text = "a")]
                left: (),
                #[adze::leaf(text = "b")]
                right: (),
            }
        };
        for (first, second) in [(&item, &pair), (&pair, &item)] {
            let module: syn::ItemMod = parse_quote! {
                #[adze::grammar("collision")]
                mod grammar { #first #second }
            };
            let grammar = generate_grammar(&module).unwrap();
            let rule = &grammar["rules"]["Item_Pair"];
            assert_eq!(rule["members"].as_array().map(Vec::len), Some(2), "{rule}");
        }
        // Without the declared type the variant gets its own rule.
        let module: syn::ItemMod = parse_quote! {
            #[adze::grammar("wrapper")]
            mod grammar {
                #[adze::language]
                pub enum Item {
                    Pair { inner: Pair },
                    X(#[adze::leaf(text = "x")] ()),
                }
                pub struct Pair {
                    #[adze::leaf(text = "a")]
                    left: (),
                    #[adze::leaf(text = "b")]
                    right: (),
                }
            }
        };
        let grammar = generate_grammar(&module).unwrap();
        let wrapper = grammar["rules"]["Item_Pair"].to_string();
        assert!(wrapper.contains(r#""name":"Pair""#), "{wrapper}");
    }

    #[test]
    fn test_transform_only_leaf_on_a_declared_type_still_expands() {
        // The matcher comes from the declared type, so the field needs
        // neither `text` nor `pattern`.
        for leaf in [
            quote::quote!(#[adze::leaf(transform = |v| v)]),
            quote::quote!(#[adze::leaf(try_transform = |v| Ok(v))]),
        ] {
            let module: syn::ItemMod = parse_quote! {
                #[adze::grammar("policy")]
                mod grammar {
                    #[adze::language]
                    pub struct Policy {
                        #leaf
                        pub token: Token,
                        #leaf
                        pub rest: Vec<Token>,
                    }
                    pub struct Token {
                        #[adze::leaf(text = "token")]
                        _keyword: (),
                    }
                }
            };
            if let Err(error) = generate_grammar(&module) {
                panic!("{leaf} on a declared type was refused: {error}");
            }
        }
    }

    #[test]
    fn test_leaf_without_a_matcher_on_a_rust_type_names_the_leaf() {
        let field: syn::ItemMod = parse_quote! {
            #[adze::grammar("policy")]
            mod grammar {
                #[adze::language]
                pub struct Policy {
                    #[adze::leaf(transform = |v| v.parse().unwrap())]
                    pub count: i32,
                }
            }
        };
        let variant: syn::ItemMod = parse_quote! {
            #[adze::grammar("policy")]
            mod grammar {
                #[adze::language]
                pub enum Expr {
                    #[adze::leaf(transform = |v| v.parse().unwrap())]
                    Num(i32),
                }
            }
        };
        for module in [&field, &variant] {
            match generate_grammar(module) {
                Err(ToolError::SynError { syn_error }) => {
                    let message = syn_error.to_string();
                    assert!(
                        message.contains("needs a string literal for `text` or `pattern`")
                            && !message.contains("not declared"),
                        "{message}"
                    );
                }
                Err(other) => panic!("expected a located error, got: {other}"),
                Ok(_) => panic!("a leaf without a matcher expanded"),
            }
        }
    }

    #[test]
    fn test_delimited_options_are_checked() {
        for (options, element, message) in [
            ("trailing = 1", "Word", "`trailing` takes `true` or `false`"),
            (
                "trailing = true, trailing = true",
                "Word",
                "`trailing` is set twice",
            ),
            (
                "trailling = true",
                "Word",
                "unknown #[adze::delimited] option `trailling`",
            ),
            (
                "trailing = true",
                "Option<Word>",
                "needs an element that is not an `Option`",
            ),
            (
                "trailing = true",
                "MaybeWord",
                "field `words`: `trailing = true` needs an element that always has text",
            ),
        ] {
            let module: syn::ItemMod = syn::parse_str(&format!(
                "#[adze::grammar(\"words\")]
                mod grammar {{
                    #[adze::language]
                    pub struct Words {{
                        #[adze::delimited(#[adze::leaf(text = \",\")] (), {options})]
                        pub words: Vec<{element}>,
                    }}
                    pub struct Word {{
                        #[adze::leaf(text = \"w\")]
                        _word: (),
                    }}
                    pub struct MaybeWord {{
                        pub word: Option<Word>,
                    }}
                }}"
            ))
            .expect("module parses");
            expect_syn_error(&module, message);
        }
    }

    #[test]
    fn test_unrelated_unicode_declaration_does_not_hide_a_missing_type() {
        let module: syn::ItemMod = parse_quote! {
            #[adze::grammar("policy")]
            mod grammar {
                #[adze::language]
                pub struct Policy {
                    pub first: Café,
                    pub second: MissingBackoff,
                }
                pub struct Café {
                    #[adze::leaf(text = "café")]
                    _keyword: (),
                }
            }
        };
        expect_syn_error(
            &module,
            "type `MissingBackoff` is not declared as a struct or enum in this grammar module",
        );
    }

    #[test]
    fn test_kelvin_sign_twin_of_an_ascii_type_is_a_spelling_error() {
        // U+212A KELVIN SIGN normalizes to ASCII `K`, so Rust treats the
        // two names as one. Declaring the ASCII name would be a duplicate.
        // The raw form of that declaration is the same name again.
        for declared in ["\u{212A}", "r#\u{212A}"] {
            let module: syn::ItemMod = syn::parse_str(&format!(
                "#[adze::grammar(\"policy\")]
                mod grammar {{
                    #[adze::language]
                    pub struct Policy {{
                        pub unit: K,
                    }}
                    pub struct {declared} {{
                        #[adze::leaf(text = \"kelvin\")]
                        _keyword: (),
                    }}
                }}"
            ))
            .expect("module parses");
            match generate_grammar(&module) {
                Err(ToolError::SynError { syn_error }) => {
                    let message = syn_error.to_string();
                    assert!(
                        message.contains("cannot resolve grammar type `K`")
                            && !message.contains("not declared"),
                        "{declared}: {message}"
                    );
                }
                Err(other) => panic!("expected a located error, got: {other}"),
                Ok(_) => panic!("a differently spelled type expanded"),
            }
        }
    }

    #[test]
    fn test_container_without_an_inner_type_is_a_located_error() {
        for (ty, container) in [
            ("Vec<>", "Vec"),
            ("Option<>", "Option"),
            ("Box<>", "Box"),
            ("Vec<0>", "Vec"),
            ("Option<'static>", "Option"),
            ("std::vec::Vec<>", "Vec"),
            ("Option<Box<>>", "Box"),
            ("(Vec<>)", "Vec"),
            ("Option<(Box<>)>", "Box"),
        ] {
            // A matcher makes the field a token, so its type is not looked up.
            for matcher in ["", "#[adze::leaf(text = \"x\")]"] {
                for body in [
                    format!("pub struct Policy {{\n{matcher} pub unit:\n{ty}, }}"),
                    format!("pub enum Policy {{\nUnit({matcher}\n{ty}), }}"),
                    format!("pub enum Policy {{\nUnit {{ {matcher} unit:\n{ty} }}, }}"),
                    format!(
                        "pub struct Policy(#[adze::delimited({matcher}\n\n{ty})]
                        #[adze::leaf(pattern = \"a\")] Vec<String>);"
                    ),
                    format!(
                        "pub struct Policy {{ #[adze::delimited({matcher}\n\n{ty})]
                        #[adze::leaf(pattern = \"a\")] units: Vec<String>, }}"
                    ),
                ] {
                    let source = format!(
                        "#[adze::grammar(\"policy\")] mod grammar {{ #[adze::language]\n{body} }}"
                    );
                    let module: syn::ItemMod = syn::parse_str(&source).expect("module parses");
                    match generate_grammar(&module) {
                        Err(ToolError::SynError { syn_error }) => {
                            assert_eq!(syn_error.span().start().line, 4, "{source}");
                            let expected = format!("`{container}` needs an inner type");
                            assert!(syn_error.to_string().contains(&expected), "{syn_error}");
                        }
                        Err(other) => panic!("expected a located error, got: {other}\n{source}"),
                        Ok(_) => panic!("expanded without an inner type:\n{source}"),
                    }
                }
            }
        }
    }

    #[test]
    fn test_declared_external_and_later_types_are_accepted_as_field_types() {
        let module: syn::ItemMod = parse_quote! {
            #[adze::grammar("policy")]
            mod grammar {
                #[adze::language]
                pub struct Policy {
                    pub first: Later,
                    pub indent: Option<Indent>,
                    pub rest: Vec<Choice>,
                }
                #[adze::external]
                pub struct Indent;
                pub enum Choice {
                    Later(Box<Later>),
                }
                pub struct Later {
                    #[adze::leaf(text = "later")]
                    _keyword: (),
                }
            }
        };
        generate_grammar(&module).expect("every referenced type is declared");
    }

    #[test]
    fn identical_variants_stop_the_build() {
        expect_syn_error(
            &parse_quote! {
                #[adze::grammar("tie")]
                mod grammar {
                    #[adze::language]
                    pub enum Pick {
                        First(#[adze::leaf(text = "1", transform = |v| v.len())] usize, Pair),
                        Other(#[adze::leaf(text = "2")] (), Pair),
                        Second { #[adze::leaf(text = "1")] one: (), pair: Box<Pair> },
                    }
                    pub struct Pair {
                        #[adze::leaf(text = "+")]
                        plus: (),
                    }
                }
            },
            "`Pick::First` and `Pick::Second` accept exactly the same input",
        );
    }

    #[test]
    fn indistinct_variants_keep_a_named_rule() {
        let module = |pair: syn::Ident| -> syn::ItemMod {
            parse_quote! {
                #[adze::grammar("same_length")]
                mod grammar {
                    #[adze::language]
                    pub enum Pick {
                        Left(#pair, Tail),
                        Right(Tail, #pair),
                        Long(#pair, Tail, Tail),
                    }
                    pub struct #pair {
                        #[adze::leaf(text = "+")]
                        plus: (),
                    }
                    pub struct Tail {
                        #[adze::leaf(text = "-")]
                        minus: (),
                    }
                }
            }
        };
        let generated = generate_grammar(&module(parse_quote!(Pair))).unwrap();
        let members = generated["rules"]["Pick"]["members"].as_array().unwrap();
        let symbol = |name| serde_json::json!({"type": "SYMBOL", "name": name});
        assert_eq!(members[..2], [symbol("Pick_Left"), symbol("Pick_Right")]);
        assert_eq!(members[2]["type"], "SEQ");
        expect_syn_error(
            &module(parse_quote!(Pick_Right)),
            "`Pick::Right` needs its own node named `Pick_Right`",
        );
        // A variant of another enum, or the token of a field, has the name.
        for other in [
            parse_quote!(
                pub enum Pick_Left {
                    #[adze::no_inline]
                    Side(Tail, Pair),
                }
            ),
            parse_quote!(
                pub struct Pick_Left {
                    #[adze::leaf(text = "!")]
                    Side: (),
                }
            ),
        ] as [syn::Item; 2]
        {
            expect_syn_error(
                &parse_quote! {
                    #[adze::grammar("same_length")]
                    mod grammar {
                        #[adze::language]
                        pub enum Pick {
                            Left_Side(Pair, Tail),
                            Right(Tail, Pair),
                            Other(Pick_Left),
                        }
                        #other
                        pub struct Pair {
                            #[adze::leaf(text = "+")]
                            plus: (),
                        }
                        pub struct Tail {
                            #[adze::leaf(text = "-")]
                            minus: (),
                        }
                    }
                },
                "`Pick::Left_Side` needs its own node named `Pick_Left_Side`",
            );
        }
    }

    #[test]
    fn test_declared_tuple_leaf_fields_survive_variant_inlining() {
        let module: syn::ItemMod = parse_quote! {
            #[adze::grammar("tuple_fields")]
            mod grammar {
                #[adze::language]
                pub enum Payload {
                    Number(#[adze::field("value")] #[adze::leaf(pattern = "[0-9]+")] usize),
                    Word(#[adze::field("value")] #[adze::leaf(text = "w")] ()),
                    Empty(#[adze::leaf(text = "-")] ()),
                }
            }
        };
        let generated = generate_grammar(&module).unwrap();
        let members = &generated["rules"]["Payload"]["members"];
        assert_eq!(
            members,
            &serde_json::json!([
                {"type": "FIELD", "name": "value", "content": {"type": "PATTERN", "value": "[0-9]+"}},
                {"type": "FIELD", "name": "value", "content": {"type": "STRING", "value": "w"}},
                {"type": "STRING", "value": "-"},
            ])
        );
    }

    #[test]
    fn test_generate_grammar_rejects_non_string_grammar_name() {
        let m: syn::ItemMod = parse_quote! {
            #[adze::grammar(42)]
            mod grammar {
                #[adze::language]
                pub struct Root {
                    #[adze::leaf(text = "a")]
                    a: (),
                }
            }
        };
        expect_syn_error(&m, "Expected string literal for grammar name");
    }

    #[test]
    fn test_generate_grammar_rejects_missing_grammar_name() {
        let m: syn::ItemMod = parse_quote! {
            mod grammar {
                #[adze::language]
                pub struct Root {
                    #[adze::leaf(text = "a")]
                    a: (),
                }
            }
        };
        expect_syn_error(&m, "Each grammar must have a name");
    }

    #[test]
    fn test_generate_grammar_rejects_out_of_line_module() {
        let m: syn::ItemMod = parse_quote! {
            #[adze::grammar("test")]
            mod grammar;
        };
        expect_syn_error(&m, "inline contents");
    }

    #[test]
    fn test_generate_grammar_rejects_missing_language_root() {
        let m: syn::ItemMod = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                pub struct NotRoot {
                    #[adze::leaf(text = "a")]
                    a: (),
                }
            }
        };
        expect_syn_error(&m, "annotated with `#[adze::language]`");
    }

    fn expect_duplicate_root_error(module: &syn::ItemMod, first: &str, second: &str) {
        match generate_grammar(module) {
            Err(ToolError::SynError { syn_error }) => {
                let message = syn_error.to_string();
                for fact in [
                    "duplicate",
                    "#[adze::language]",
                    first,
                    second,
                    "parse entry point",
                ] {
                    assert!(
                        message.contains(fact),
                        "duplicate-root diagnostic must name both roots, got: {message}"
                    );
                }
            }
            Err(other) => panic!("expected a spanned syntax error, got: {other}"),
            Ok(_) => panic!("duplicate language roots unexpectedly expanded without error"),
        }
    }

    #[test]
    fn test_generate_grammar_rejects_duplicate_language_roots() {
        let m: syn::ItemMod = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub struct First {
                    #[adze::leaf(text = "a")]
                    a: (),
                }
                #[adze::language]
                pub struct Second {
                    #[adze::leaf(text = "b")]
                    b: (),
                }
            }
        };
        expect_duplicate_root_error(&m, "First", "Second");
    }

    #[test]
    fn test_generate_grammar_rejects_duplicate_language_roots_across_enum_and_struct() {
        let m: syn::ItemMod = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub struct First {
                    #[adze::leaf(text = "a")]
                    a: (),
                }
                #[adze::language]
                pub enum Second {
                    Value(u16),
                }
            }
        };
        expect_duplicate_root_error(&m, "First", "Second");
    }

    #[test]
    fn test_generate_grammar_accepts_single_language_root() {
        let m: syn::ItemMod = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub struct Only {
                    #[adze::leaf(text = "a")]
                    a: (),
                }
            }
        };
        let grammar = generate_grammar(&m).expect("one language root is valid");
        assert_eq!(
            grammar["start_symbol"].as_str(),
            Some("Only"),
            "single root must remain the start symbol"
        );
    }

    /// The two bindings of one declared label must keep the label as their
    /// FIELD name while generating distinct helper symbols, so neither
    /// definition replaces the other (#1467).
    #[test]
    fn test_repeated_field_label_binds_distinct_helper_symbols() {
        let m: syn::ItemMod = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub struct Root {
                    #[adze::leaf(text = "(")]
                    pub _open: (),
                    #[adze::field("item")]
                    #[adze::leaf(pattern = r"\d+")]
                    pub first: i32,
                    #[adze::field("item")]
                    #[adze::leaf(pattern = r"[a-z]+")]
                    pub second: Option<String>,
                    #[adze::leaf(text = ")")]
                    pub _close: (),
                }
            }
        };
        let grammar = generate_grammar(&m).expect("repeated field labels expand");
        let rules = &grammar["rules"];

        let first_helper = &rules["Root_item_1"];
        let second_helper = &rules["Root_item_2"];
        assert_eq!(first_helper["type"].as_str(), Some("PATTERN"));
        assert_eq!(second_helper["type"].as_str(), Some("PATTERN"));
        assert_eq!(first_helper["value"].as_str(), Some(r"\d+"));
        assert_eq!(second_helper["value"].as_str(), Some(r"[a-z]+"));

        let members = grammar["rules"]["Root"]["members"]
            .as_array()
            .expect("Root is a sequence");
        assert_eq!(members[1]["type"].as_str(), Some("FIELD"));
        assert_eq!(members[1]["name"].as_str(), Some("item"));
        assert_eq!(members[1]["content"]["name"].as_str(), Some("Root_item_1"));
        assert_eq!(members[2]["type"].as_str(), Some("CHOICE"));
        let optional = &members[2]["members"][1];
        assert_eq!(optional["type"].as_str(), Some("FIELD"));
        assert_eq!(optional["name"].as_str(), Some("item"));
        assert_eq!(optional["content"]["name"].as_str(), Some("Root_item_2"));
    }

    /// A label bound once keeps the historical helper name, so grammars that
    /// already carried this shape expand byte-for-byte as before.
    #[test]
    fn test_single_field_label_keeps_historical_helper_symbol() {
        let m: syn::ItemMod = parse_quote! {
            #[adze::grammar("test")]
            mod grammar {
                #[adze::language]
                pub struct Only {
                    #[adze::field("value")]
                    #[adze::leaf(pattern = r"\d+")]
                    pub value: i32,
                }
            }
        };
        let grammar = generate_grammar(&m).expect("single field label expands");
        assert_eq!(
            grammar["rules"]["Only_value"]["value"].as_str(),
            Some(r"\d+"),
            "the unqualified label remains the helper key"
        );
    }
}
