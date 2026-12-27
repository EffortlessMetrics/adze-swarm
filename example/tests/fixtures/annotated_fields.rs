//! Independent expectations for the annotated grammars in fielded_cardinality_contract.rs.
//! The builder and runtime tests each compare their own public output with these rows.

use serde_json::{Value, json};

pub const CARDINALITY: &str = "fielded_cardinality_contract";
pub const BINDING: &str = "fielded_repeated_binding_contract";
pub const LISTS: &str = "fielded_list_alternatives";

pub struct Field {
    pub owner: &'static str,
    pub name: &'static str,
    pub required: bool,
    pub multiple: bool,
    pub targets: &'static [(&'static str, bool)],
}

const NUMBER: (&str, bool) = (r"_/\d+/", false);
const WORD: (&str, bool) = ("_/[a-z]+/", false);
const PAYLOAD: (&str, bool) = ("Payload", true);

fn expectations(grammar: &str) -> &'static [Field] {
    match grammar {
        CARDINALITY => &[
            Field {
                owner: "Pair",
                name: "first",
                required: true,
                multiple: false,
                targets: &[NUMBER],
            },
            Field {
                owner: "Pair",
                name: "second",
                required: false,
                multiple: false,
                targets: &[WORD],
            },
            Field {
                owner: "Content",
                name: "value",
                required: true,
                multiple: false,
                targets: &[PAYLOAD],
            },
            Field {
                owner: "List",
                name: "item",
                required: false,
                multiple: true,
                targets: &[PAYLOAD],
            },
            Field {
                owner: "Payload",
                name: "value",
                required: true,
                multiple: false,
                targets: &[WORD, NUMBER],
            },
        ],
        BINDING => &[Field {
            owner: "Root",
            name: "item",
            required: true,
            multiple: true,
            targets: &[WORD, NUMBER],
        }],
        LISTS => &[Field {
            owner: "Root",
            name: "value",
            required: false,
            multiple: true,
            targets: &[("_/[0-9]+/", false), WORD],
        }],
        _ => panic!("no field expectations for {grammar}"),
    }
}

/// JSON target names are ordered by spelling. The document has its own ID order.
pub fn check_node_types(grammar: &str, json: &str) -> &'static [Field] {
    let nodes: Vec<Value> = serde_json::from_str(json).unwrap();
    let fields = expectations(grammar);
    for field in fields {
        let mut owners = nodes
            .iter()
            .filter(|n| n["type"] == field.owner && n["named"] == true);
        let owner = owners
            .next()
            .unwrap_or_else(|| panic!("{grammar} missing {}", field.owner));
        assert!(
            owners.next().is_none(),
            "{grammar} duplicate {}",
            field.owner
        );
        let targets: Vec<_> = field
            .targets
            .iter()
            .map(|(name, named)| json!({"type":name,"named":named}))
            .collect();
        assert_eq!(
            owner["fields"][field.name],
            json!({
                "required": field.required, "multiple":field.multiple, "types":targets
            }),
            "{grammar} {}.{}",
            field.owner,
            field.name
        );
    }
    fields
}
