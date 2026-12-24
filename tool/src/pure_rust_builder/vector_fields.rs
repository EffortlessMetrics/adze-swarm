//! Bind explicit annotated Vec declarations to their prepared parser sites.
//!
//! The LR grammar and its native rule widths stay physical. Restore a source
//! Repeat/RepeatOne only for the common semantic pass, so node-types, typed CST
//! and document field facts all use the same authority.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

use adze_glr_core::FirstFollowSets;
use adze_ir::{Grammar, Symbol, SymbolId};
use adze_tablegen::field_projection::{OwnerProjection, RepeatCarrier, TransparentCarrier};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    element_field: String,
    item: String,
    delimiter: Option<String>,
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
    pub(super) fn from_json(grammar: &mut Grammar, json: &Value) -> Result<Self> {
        let mut declarations = BTreeMap::new();
        let Some(rules) = json.get("rules").and_then(Value::as_object) else {
            return Ok(Self::default());
        };
        for (name, rule) in rules {
            let Some(origin) = rule.get("adze_vector") else {
                continue;
            };
            let entry = grammar
                .find_symbol_by_name(name)
                .with_context(|| format!("unknown annotated vector rule '{name}'"))?;
            let declaration = serde_json::from_value(origin.clone())
                .with_context(|| format!("invalid vector declaration on '{name}'"))?;
            declarations.insert(entry, declaration);
        }
        if declarations.is_empty() {
            return Ok(Self::default());
        }
        // A nonempty inlined list selects its named entry. On the empty
        // branch the optional helper is the only surviving node. Give that
        // helper an identity derived from the declared list, never from its
        // allocation order. Neither a zero width nor a hidden name proves
        // which constructor was selected.
        let single_fields: BTreeSet<_> = grammar
            .all_rules()
            .filter_map(|rule| {
                let [Symbol::NonTerminal(helper)] = rule.rhs.as_slice() else {
                    return None;
                };
                matches!(rule.fields.as_slice(), [(_, 0)]).then_some(*helper)
            })
            .collect();
        let mut occupied: BTreeSet<_> = grammar.rule_names.values().cloned().collect();
        for (&helper, origin) in &grammar.optional_origins {
            let Symbol::NonTerminal(entry) = origin.present else {
                continue;
            };
            if !single_fields.contains(&helper) || !declarations.contains_key(&entry) {
                continue;
            }
            let entry_name = grammar
                .rule_names
                .get(&entry)
                .context("missing vector rule")?;
            let name = format!("_adze_optional_{entry_name}");
            ensure!(
                occupied.insert(name.clone()),
                "generated optional vector name '{name}' is already in use"
            );
            grammar.rule_names.insert(helper, name);
        }
        Ok(Self(declarations))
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
                    let slot = source
                        .to_mut()
                        .rules
                        .get_mut(&owner.owner)
                        .and_then(|rules| rules.get_mut(ordinal))
                        .and_then(|rule| rule.rhs.get_mut(field.position))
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
                let [_, Symbol::NonTerminal(helper)] = first.rhs.as_slice() else {
                    return None;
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
                if rules.len() != 1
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
        let module = syn::parse_quote! {
            #[adze::grammar("vector_nodes")]
            mod grammar {
                #[adze::language]
                pub struct List {
                    #[adze::leaf(text = "[")]
                    open: (),
                    #[adze::field("item")]
                    #[adze::delimited(#[adze::leaf(text = ",")] ())]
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
    fn empty_variant_identity_needs_the_declared_list_and_a_unique_name() {
        let module = syn::parse_quote! {
            #[adze::grammar("optional_vector_identity")]
            mod grammar {
                #[adze::language]
                pub enum List {
                    Words {
                        #[adze::field("value")]
                        #[adze::leaf(pattern = "[a-z]+")]
                        values: Vec<String>,
                    },
                    Number(#[adze::leaf(pattern = "[0-9]+")] usize),
                }
            }
        };
        let mut source = crate::expansion::generate_grammar(&module).unwrap();
        let name = "_adze_optional_List_Words_value_vec_contents";
        let output = |source: &Value| {
            let mut grammar = crate::pure_rust_builder::grammar_from_value(source)?;
            VectorOrigins::from_json(&mut grammar, source)?;
            Ok::<_, anyhow::Error>(grammar)
        };
        for _ in 0..2 {
            let grammar = output(&source).unwrap();
            let helper = grammar.find_symbol_by_name(name).unwrap();
            let entry = grammar
                .find_symbol_by_name("List_Words_value_vec_contents")
                .unwrap();
            assert_eq!(
                grammar.optional_origins[&helper].present,
                Symbol::NonTerminal(entry)
            );
            let rules = std::mem::take(source["rules"].as_object_mut().unwrap());
            source["rules"] = Value::Object(rules.into_iter().rev().collect());
        }
        let mut collision = source.clone();
        collision["rules"][name] = json!({"type": "STRING", "value": "reserved"});
        assert!(
            output(&collision)
                .unwrap_err()
                .to_string()
                .contains("already in use")
        );
        source["rules"]["List_Words_value_vec_contents"]
            .as_object_mut()
            .unwrap()
            .remove("adze_vector");
        assert!(output(&source).unwrap().find_symbol_by_name(name).is_none());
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
}
