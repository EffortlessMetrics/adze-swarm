//! Render the producer's schema directly. The decoded rules lack the source
//! names, alternatives and cardinalities needed to infer these facts again.

use adze_glr_core::ParseTable;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

use crate::generated_schema::GeneratedFieldSchemaV1;

pub(super) fn node_types(
    schema: &GeneratedFieldSchemaV1,
    table: &ParseTable,
) -> Result<String, String> {
    let symbols: BTreeMap<_, _> = table
        .symbol_metadata
        .iter()
        .map(|metadata| (metadata.symbol_id.0, metadata))
        .collect();
    let targets = |ids: &[u16]| -> Result<Vec<Value>, String> {
        let mut types = BTreeSet::new();
        for id in ids {
            let kind = symbols
                .get(id)
                .ok_or_else(|| format!("no metadata for generated symbol {id}"))?;
            types.insert((&kind.name, kind.is_named || kind.is_supertype));
        }
        Ok(types
            .into_iter()
            .map(|(name, named)| json!({"type":name,"named":named}))
            .collect())
    };
    let mut fields = BTreeMap::new();
    for field in schema.facts {
        fields
            .entry(field.owner)
            .or_insert_with(BTreeMap::new)
            .insert(
                field.name,
                json!({
                    "required":field.required,
                    "multiple":field.multiple,
                    "types":targets(field.targets)?,
                }),
            );
    }
    let mut children = BTreeMap::new();
    for child in schema.children {
        children.insert(
            child.owner,
            json!({
                "required":child.required,
                "multiple":child.multiple,
                "types":targets(child.targets)?,
            }),
        );
    }
    let mut subtypes = BTreeMap::new();
    for fact in schema.subtypes {
        if !symbols
            .get(&fact.supertype)
            .is_some_and(|kind| kind.is_supertype)
        {
            return Err(format!(
                "generated subtype owner {} is not a declared supertype",
                fact.supertype
            ));
        }
        subtypes.insert(fact.supertype, targets(fact.targets)?);
    }
    let mut rows = Vec::new();
    for (id, kind) in symbols {
        // Match the static inventory: named visible kinds and declared
        // supertypes. Anonymous tokens are targets, not top-level entries.
        if !(kind.is_named && kind.is_visible || kind.is_supertype) {
            continue;
        }
        let mut row = serde_json::Map::new();
        row.insert("type".into(), json!(kind.name));
        row.insert("named".into(), json!(kind.is_named || kind.is_supertype));
        if !kind.is_supertype
            && let Some(properties) = fields.remove(&id)
        {
            row.insert(
                "fields".into(),
                Value::Object(
                    properties
                        .into_iter()
                        .map(|(field, value)| (field.to_owned(), value))
                        .collect(),
                ),
            );
        }
        if let Some(types) = subtypes.remove(&id) {
            row.insert("subtypes".into(), Value::Array(types));
        } else if !kind.is_supertype
            && let Some(child) = children.remove(&id)
        {
            row.insert("children".into(), child);
        }
        rows.push(Value::Object(row));
    }
    serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())
}
