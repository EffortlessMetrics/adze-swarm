//! Bind explicit annotated Vec declarations to their prepared parser sites.
//!
//! The LR grammar and its native rule widths stay physical. Restore a source
//! Repeat/RepeatOne only for the common semantic pass, so node-types, typed CST
//! and document field facts all use the same authority.

use std::{borrow::Cow, collections::BTreeMap};

use adze_glr_core::FirstFollowSets;
use adze_ir::{Grammar, Symbol, SymbolId};
use adze_tablegen::field_projection::{OwnerProjection, RepeatCarrier, TransparentCarrier};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    element_field: String,
    item: String,
    delimiter: Option<String>,
    /// The list may end with one more delimiter.
    #[serde(default)]
    trailing: bool,
}

#[derive(Default)]
pub(super) struct VectorOrigins(BTreeMap<SymbolId, Declaration>);

pub(super) struct VectorCarrier {
    pub(super) entry: SymbolId,
    pub(super) item: SymbolId,
    pub(super) repeat: RepeatCarrier,
    pub(super) transition: TransparentCarrier,
}

pub(super) struct PreparedFields<'a> {
    pub(super) source: Cow<'a, Grammar>,
    pub(super) programs: Vec<OwnerProjection>,
    pub(super) vectors: BTreeMap<(SymbolId, usize, usize), VectorCarrier>,
}

impl VectorOrigins {
    // These declarations name the original carrier and its physical slots.
    // An unrelated inline declaration need not invalidate the vector.
    pub(super) fn protect_inline(
        &self,
        grammar: &Grammar,
        fixed: &mut std::collections::BTreeSet<SymbolId>,
    ) {
        for (entry, declaration) in &self.0 {
            fixed.insert(*entry);
            fixed.extend(grammar.find_symbol_by_name(&declaration.item));
            if let Some(delimiter) = &declaration.delimiter {
                fixed.extend(grammar.find_symbol_by_name(delimiter));
            }
        }
    }

    pub(super) fn convert_json(
        mut converter: crate::grammar_js::GrammarJsConverter,
        json: &Value,
    ) -> Result<(Grammar, Self)> {
        let mut declared = Vec::new();
        if let Some(rules) = json.get("rules").and_then(Value::as_object) {
            for (name, rule) in rules {
                let Some(origin) = rule.get("adze_vector") else {
                    continue;
                };
                let declaration: Declaration = serde_json::from_value(origin.clone())
                    .with_context(|| format!("invalid vector declaration on '{name}'"))?;
                if declaration.delimiter.is_none() {
                    converter.declare_plain_vector(
                        name,
                        &declaration.element_field,
                        &declaration.item,
                    )?;
                }
                declared.push((name, declaration));
            }
        }
        let mut grammar = converter.convert()?;
        let mut declarations = BTreeMap::new();
        for (name, declaration) in declared {
            let entry = grammar
                .find_symbol_by_name(name)
                .with_context(|| format!("unknown annotated vector rule '{name}'"))?;
            if declaration.trailing {
                split_trailing(&mut grammar, entry, &declaration)
                    .with_context(|| format!("stale trailing delimiter on '{name}'"))?;
            }
            declarations.insert(entry, declaration);
        }
        Ok((grammar, Self(declarations)))
    }
    pub(super) fn prepare<'a>(
        &self,
        grammar: &'a Grammar,
        sets: &FirstFollowSets,
    ) -> Result<PreparedFields<'a>> {
        let mut source = Cow::Borrowed(grammar);
        let programs = adze_tablegen::field_projection::for_grammar(grammar);
        let mut vectors = BTreeMap::new();
        for owner in &programs {
            for (ordinal, alternative) in owner.alternatives.iter().enumerate() {
                for field in &alternative.fields {
                    let Some(declaration) = self.0.get(&field.target) else {
                        continue;
                    };
                    // Preserve unsupported projection boundaries. A vector must
                    // own this exact slot, directly or via a recorded optional.
                    if field.repeat.is_some() || field.transparent.is_some() {
                        continue;
                    }
                    let entry = field.target;
                    let (item, carrier) = declaration.bind(grammar, entry).with_context(|| {
                        format!(
                            "stale vector declaration for {:?}.{}",
                            owner.owner, field.name
                        )
                    })?;
                    if sets.is_nullable(carrier.item) {
                        // A named empty value must never turn into absence.
                        continue;
                    }
                    let binding = grammar
                        .fields
                        .iter()
                        .find_map(|(id, name)| (*name == field.name).then_some(*id))
                        .context("missing prepared vector field")?;
                    let rule = source
                        .to_mut()
                        .rules
                        .get_mut(&owner.owner)
                        .and_then(|rules| rules.get_mut(ordinal))
                        .context("missing prepared vector owner rule")?;
                    let slot = rule
                        .rhs
                        .get_mut(field.position)
                        .context("missing prepared vector owner slot")?;
                    let expected = field.optional.as_ref().map_or(entry, |o| o.helper);
                    ensure!(
                        *slot == Symbol::NonTerminal(expected),
                        "stale vector owner slot"
                    );
                    *slot = if field.optional.is_some() {
                        Symbol::Repeat(Box::new(item))
                    } else {
                        Symbol::RepeatOne(Box::new(item))
                    };
                    // An `Option` around the list binds the field through its
                    // helper, which no longer stands in this slot.
                    if !rule.fields.contains(&(binding, field.position)) {
                        rule.fields.push((binding, field.position));
                    }
                    vectors.insert((owner.owner, ordinal, field.position), carrier);
                }
            }
        }
        Ok(PreparedFields {
            source,
            programs,
            vectors,
        })
    }
}

/// The converter puts the optional last delimiter in a helper rule. Give the
/// list one alternative without it and one with it instead, so that every
/// consumer sees the delimiter as a direct child of the list.
fn split_trailing(grammar: &mut Grammar, entry: SymbolId, declared: &Declaration) -> Result<()> {
    let delimiter = declared
        .delimiter
        .as_deref()
        .and_then(|name| grammar.find_symbol_by_name(name))
        .context("missing delimiter")?;
    let separator = grammar
        .wrapper_token_relations
        .get(&delimiter)
        .copied()
        .context("delimiter is not a token")?;
    let [.., Symbol::NonTerminal(helper)] = grammar
        .rules
        .get(&entry)
        .and_then(|rules| rules.first())
        .context("missing list rule")?
        .rhs
        .as_slice()
    else {
        bail!("expected an optional delimiter");
    };
    let helper = *helper;
    ensure!(
        grammar.optional_origins.get(&helper).is_some_and(|origin| {
            [Symbol::NonTerminal(delimiter), Symbol::Terminal(separator)].contains(&origin.present)
        }),
        "the last delimiter differs from the declared one"
    );
    let production_id = super::alloc_production_id(grammar)?;
    let rules = grammar.rules.get_mut(&entry).context("missing list rule")?;
    let [list] = rules.as_mut_slice() else {
        bail!("expected one list rule");
    };
    ensure!(list.rhs.len() == 3, "expected an optional delimiter");
    list.rhs.pop();
    let mut ended = list.clone();
    ended.rhs.push(Symbol::Terminal(separator));
    ended.production_id = production_id;
    rules.push(ended);
    // The converter made this helper for the list alone.
    grammar.rules.shift_remove(&helper);
    grammar.rule_names.shift_remove(&helper);
    grammar.optional_origins.shift_remove(&helper);
    Ok(())
}

impl Declaration {
    fn bind(&self, grammar: &Grammar, entry: SymbolId) -> Option<(Symbol, VectorCarrier)> {
        let resolve = |name: &str| {
            let id = grammar.find_symbol_by_name(name)?;
            Some(match grammar.wrapper_token_relations.get(&id) {
                Some(token) => Symbol::Terminal(*token),
                None => Symbol::NonTerminal(id),
            })
        };
        let item = resolve(&self.item)?;
        let (Symbol::Terminal(target) | Symbol::NonTerminal(target)) = item else {
            return None;
        };
        let element = grammar
            .fields
            .iter()
            .find_map(|(id, name)| (name == &self.element_field).then_some(*id))?;
        let rules = grammar.rules.get(&entry)?;
        let first = rules.first()?;
        if first.fields != [(element, 0)] || first.rhs.first() != Some(&item) || target == entry {
            return None;
        }
        let (helper, transition) = match &self.delimiter {
            Some(delimiter) => {
                let separator @ Symbol::Terminal(_) = resolve(delimiter)? else {
                    return None;
                };
                let [_, rest @ Symbol::NonTerminal(helper)] = first.rhs.as_slice() else {
                    return None;
                };
                let ends = match (self.trailing, rules.as_slice()) {
                    (false, [_]) => true,
                    (true, [_, last]) => {
                        last.fields == first.fields
                            && last.rhs == [item.clone(), rest.clone(), separator.clone()]
                    }
                    _ => false,
                };
                let [empty, recursive] = grammar.rules.get(helper)?.as_slice() else {
                    return None;
                };
                let [Symbol::NonTerminal(loop_id), Symbol::NonTerminal(tail)] =
                    recursive.rhs.as_slice()
                else {
                    return None;
                };
                let [pair] = grammar.rules.get(tail)?.as_slice() else {
                    return None;
                };
                if !ends
                    || !empty.rhs.is_empty()
                    || !empty.fields.is_empty()
                    || !recursive.fields.is_empty()
                    || loop_id != helper
                    || pair.rhs != [separator, item.clone()]
                    || pair.fields != [(element, 1)]
                {
                    return None;
                }
                (
                    *helper,
                    TransparentCarrier {
                        helper: *tail,
                        position: 1,
                    },
                )
            }
            None => {
                let [_, recursive] = rules.as_slice() else {
                    return None;
                };
                if first.rhs.len() != 1
                    || !recursive.fields.is_empty()
                    || recursive.rhs != [Symbol::NonTerminal(entry), item.clone()]
                {
                    return None;
                }
                (
                    entry,
                    TransparentCarrier {
                        helper: entry,
                        position: 0,
                    },
                )
            }
        };
        Some((
            item,
            VectorCarrier {
                entry,
                item: target,
                repeat: RepeatCarrier {
                    helper,
                    recursive_alternative: 1,
                    empty_alternative: 0,
                },
                transition,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pure_rust_builder::{BuildOptions, build_parser_from_json};
    use serde_json::json;

    fn annotated_list() -> Value {
        list_with_delimiter(true)
    }

    fn list_with_delimiter(delimited: bool) -> Value {
        list_with(
            delimited.then(|| quote::quote!(#[adze::delimited(#[adze::leaf(text = ",")] ())])),
        )
    }

    fn list_with(delimiter: Option<proc_macro2::TokenStream>) -> Value {
        let module = syn::parse_quote! {
            #[adze::grammar("vector_nodes")]
            mod grammar {
                #[adze::language]
                pub struct List {
                    #[adze::leaf(text = "[")]
                    open: (),
                    #[adze::field("item")]
                    #delimiter
                    items: Vec<Payload>,
                    #[adze::leaf(text = "]")]
                    close: (),
                }
                pub enum Payload {
                    Number(#[adze::leaf(pattern = "[0-9]+")] usize),
                    Word(#[adze::leaf(pattern = "[a-z]+")] String),
                }
            }
        };
        crate::expansion::generate_grammar(&module).unwrap()
    }

    fn nodes(input: &Value) -> Result<Value> {
        let out = tempfile::tempdir()?;
        let result = build_parser_from_json(
            input.to_string(),
            BuildOptions {
                out_dir: out.path().to_string_lossy().into_owned(),
                ..BuildOptions::default()
            },
        )?;
        let nodes: Value = serde_json::from_str(&result.node_types_json)?;
        let owner = nodes
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["type"] == "List")
            .unwrap();
        Ok(owner["fields"]["item"].clone())
    }

    #[test]
    fn undelimited_vector_preserves_the_declared_field_contract() {
        let source = list_with_delimiter(false);
        let expected = json!({"multiple": true, "required": false, "types": [{"type":"Payload","named":true}]});
        assert_eq!(nodes(&source).unwrap(), expected);
        for key in ["element_field", "item", "delimiter"] {
            let mut stale = source.clone();
            stale["rules"]["List_item_vec_contents"]["adze_vector"][key] = json!("List");
            let error = nodes(&stale).unwrap_err();
            assert!(
                format!("{error:#}").contains("stale vector declaration"),
                "{key}: {error:#}"
            );
        }
    }

    #[test]
    fn an_optional_vector_has_the_contract_of_a_plain_one() {
        let expected = json!({"multiple": true, "required": false, "types": [{"type":"Payload","named":true}]});
        for non_empty in [false, true] {
            let module = syn::parse_quote! {
                #[adze::grammar("optional_vector")]
                mod grammar {
                    #[adze::language]
                    pub struct List {
                        #[adze::leaf(text = "[")]
                        open: (),
                        #[adze::field("item")]
                        #[adze::repeat(non_empty = #non_empty)]
                        items: Option<Vec<Payload>>,
                    }
                    pub enum Payload {
                        Number(#[adze::leaf(pattern = "[0-9]+")] usize),
                        Word(#[adze::leaf(pattern = "[a-z]+")] String),
                    }
                }
            };
            let source = crate::expansion::generate_grammar(&module).unwrap();
            assert_eq!(nodes(&source).unwrap(), expected, "{non_empty}");
        }
    }

    #[test]
    fn annotated_vector_node_types_need_a_declared_origin() {
        let mut source = annotated_list();
        let expected =
            json!({"multiple":true,"required":false,"types":[{"type":"Payload","named":true}]});
        assert_eq!(nodes(&source).unwrap(), expected);
        let rules = std::mem::take(source["rules"].as_object_mut().unwrap());
        source["rules"] = Value::Object(rules.into_iter().rev().collect());
        assert_eq!(nodes(&source).unwrap(), expected);

        // An otherwise identical imported grammar owns an ordinary named
        // container. Neither its spelling nor its shape grants transparency.
        source["rules"]["List_item_vec_contents"]
            .as_object_mut()
            .unwrap()
            .remove("adze_vector");
        assert_eq!(
            nodes(&source).unwrap(),
            json!({
                "multiple":false,"required":false,
                "types":[{"type":"List_item_vec_contents","named":true}]
            })
        );
    }

    #[test]
    fn named_separator_keeps_its_own_physical_child_grant() {
        let module = syn::parse_quote! {
            #[adze::grammar("named_separator")]
            mod grammar {
                pub struct Comma { #[adze::leaf(text = ",")] comma: () }
                #[adze::language]
                pub struct List {
                    #[adze::delimited(Comma)]
                    #[adze::leaf(pattern = "[0-9]+")]
                    items: Vec<u32>,
                }
            }
        };
        let source = crate::expansion::generate_grammar(&module).unwrap();
        let contents = &source["rules"]["List_items_vec_contents"];
        assert_eq!(contents["type"], "SEQ");
        assert!(contents.get("adze_vector").is_none());
    }

    #[test]
    fn reject_stale_annotated_vector_declarations() {
        for key in ["item", "element_field", "delimiter"] {
            let mut source = annotated_list();
            source["rules"]["List_item_vec_contents"]["adze_vector"][key] = json!("List");
            let error = nodes(&source).unwrap_err();
            assert!(
                error.to_string().contains("stale vector declaration"),
                "{key}: {error}"
            );
        }
    }

    #[test]
    fn reject_a_trailing_delimiter_that_differs_from_its_declaration() {
        let comma = quote::quote!(
            #[adze::delimited(#[adze::leaf(text = ",")] (), trailing = true)]
        );
        let mut source = list_with(Some(comma));
        nodes(&source).unwrap();
        let last = &mut source["rules"]["List_item_vec_contents"]["members"][2]["members"][1];
        assert_eq!(last["type"], "SYMBOL");
        *last = json!({ "type": "STRING", "value": ";" });
        let error = nodes(&source).unwrap_err();
        assert!(
            format!("{error:#}").contains("stale trailing delimiter"),
            "{error:#}"
        );
    }
}
