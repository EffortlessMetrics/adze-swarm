//! Node types of a grammar with aliases, against Tree-sitter's own file.
//! `node-types.json` beside the grammar is what tree-sitter 0.25.10 writes.

use adze_tool::pure_rust_builder::{BuildOptions, build_parser_from_grammar_js};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// Rows by name, without the order of types and without the `root` and
/// `extra` marks and empty field lists that only Tree-sitter writes.
fn rows(json: &str) -> BTreeMap<(String, bool), Value> {
    let rows: Vec<Value> = serde_json::from_str(json).unwrap();
    let count = rows.len();
    let rows: BTreeMap<_, _> = rows
        .into_iter()
        .map(|mut row| {
            let object = row.as_object_mut().unwrap();
            object.remove("root");
            object.remove("extra");
            if object.get("fields") == Some(&serde_json::json!({})) {
                object.remove("fields");
            }
            let mut lists = Vec::new();
            for (name, value) in object {
                match name.as_str() {
                    "fields" => lists.extend(value.as_object_mut().unwrap().values_mut()),
                    "children" => lists.push(value),
                    _ => {}
                }
            }
            for list in lists {
                let types = list["types"].as_array_mut().unwrap();
                types.sort_by_key(ToString::to_string);
            }
            let key = (
                row["type"].as_str().unwrap().to_owned(),
                row["named"].as_bool().unwrap(),
            );
            (key, row)
        })
        .collect();
    assert_eq!(rows.len(), count, "each kind has one row");
    rows
}

#[test]
fn aliases_have_the_node_types_of_tree_sitter() {
    let out = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/node_types_aliases");
    let options = BuildOptions {
        out_dir: out.path().display().to_string(),
        emit_artifacts: false,
        compress_tables: true,
    };
    let built = build_parser_from_grammar_js(&fixture.join("grammar.js"), options).unwrap();
    let actual = rows(&built.node_types_json);
    let expected = rows(include_str!("fixtures/node_types_aliases/node-types.json"));
    assert_eq!(
        actual.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>()
    );
    for (kind, row) in expected {
        assert_eq!(actual[&kind], row, "{kind:?}");
    }
}
