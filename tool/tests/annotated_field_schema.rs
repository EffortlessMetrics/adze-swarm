//! Check the builder's JSON before a runtime descriptor or document is involved.

#[path = "../../example/tests/fixtures/annotated_fields.rs"]
mod expected;

use adze_tool::pure_rust_builder::{BuildOptions, build_parser_for_crate};
use std::path::Path;

#[test]
fn annotated_fields_survive_generation_in_both_table_layouts() -> anyhow::Result<()> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../example/src/fielded_cardinality_contract.rs");
    let generate = |compress_tables| -> anyhow::Result<_> {
        let dir = tempfile::tempdir()?;
        let parsers = build_parser_for_crate(
            &source,
            BuildOptions {
                out_dir: dir.path().to_str().unwrap().to_owned(),
                emit_artifacts: false,
                compress_tables,
            },
        )?;
        let actual = [expected::CARDINALITY, expected::BINDING, expected::LISTS].map(|name| {
            let mut matching = parsers.iter().filter(|p| p.grammar_name == name);
            let result = matching.next().unwrap_or_else(|| panic!("missing {name}"));
            assert!(matching.next().is_none(), "duplicate {name}");
            expected::check_node_types(name, &result.node_types_json);
            result.node_types_json.clone()
        });
        Ok(actual)
    };
    assert_eq!(
        generate(false)?,
        generate(true)?,
        "table layout changed node types"
    );
    Ok(())
}
