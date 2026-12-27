//! Compare the public native readers to the actual normalized input to codegen.
//! The decoder cannot reconstruct arbitrary RHS targets from TS_RULES, which
//! exposes only the owner and physical width.
use adze::decoder::{decode_grammar, decode_parse_table};
use serde_json::Value;
use std::collections::BTreeMap;

#[test]
fn generated_python_metadata_preserves_rule_and_field_identities() {
    let source: Value = serde_json::from_str(include_str!(concat!(
        env!("OUT_DIR"),
        "/grammar_python_subset/grammar.ir.json"
    )))
    .unwrap();
    let language = adze_python_subset::get_language();
    let grammar = decode_grammar(language);
    let table = decode_parse_table(language);
    let ids = source["production_ids"].as_object().unwrap();
    assert_eq!(grammar.production_ids.len(), ids.len());
    assert_eq!(table.rules.len(), ids.len());
    assert_eq!(
        grammar.fields.len(),
        source["fields"].as_object().unwrap().len()
    );
    // ABI field IDs are lexicographic name indices. The source map uses
    // declaration IDs, so compare the names at each end of the relation.
    let mut names: Vec<_> = source["fields"]
        .as_object()
        .unwrap()
        .values()
        .map(|name| name.as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(table.field_names, names);
    for (field, name) in &grammar.fields {
        assert_eq!(table.field_names[usize::from(field.0)], *name);
    }
    let tokens = source["tokens"].as_object().unwrap();
    assert_eq!(grammar.tokens.len(), tokens.len());
    for (id, token) in &grammar.tokens {
        assert_eq!(tokens[&id.0.to_string()]["name"], token.name);
    }
    // Compare the full declarations, including external extras. This is
    // metadata parity only. No scanner callback runs in this test.
    let mut extras: Vec<_> = source["extras"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_u64().unwrap())
        .collect();
    extras.sort_unstable();
    assert!(extras.iter().any(|id| tokens.contains_key(&id.to_string())));
    assert!(extras.iter().any(|id| {
        grammar
            .externals
            .iter()
            .any(|e| u64::from(e.symbol_id.0) == *id)
    }));
    assert_eq!(grammar.extras, table.extras);
    for id in &table.extras {
        let metadata = &table.symbol_metadata[table.symbol_to_index[id]];
        assert!(metadata.is_terminal && metadata.is_extra);
    }
    assert_eq!(
        grammar
            .extras
            .iter()
            .map(|x| u64::from(x.0))
            .collect::<Vec<_>>(),
        extras
    );
    let mut positions = BTreeMap::<_, usize>::new();
    let mut fields = 0;
    let mut empty_rules = 0;
    for (id, rule) in grammar.all_rules_with_ids() {
        let ordinal = positions.entry(rule.lhs).or_default();
        let row = &source["rules"][rule.lhs.0.to_string()][*ordinal];
        *ordinal += 1;
        let pid = rule.production_id.0;
        assert_eq!(row["lhs"], rule.lhs.0);
        assert_eq!(row["production_id"], pid);
        assert_eq!(ids[&id.0.to_string()], pid);
        assert_eq!(grammar.production_id_for_rule(id), Some(rule.production_id));
        let width = row["rhs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| *s != "Epsilon")
            .count();
        let parsed = &table.rules[usize::from(id.0)];
        assert_eq!(parsed.lhs, rule.lhs);
        assert_eq!(usize::from(parsed.rhs_len), width);
        assert_eq!(rule.rhs.len(), width);
        empty_rules += usize::from(width == 0);
        let row_fields = row["fields"].as_array().unwrap();
        assert_eq!(rule.fields.len(), row_fields.len());
        for (&(field, position), expected) in rule.fields.iter().zip(row_fields) {
            let declared = expected[0].as_u64().unwrap();
            assert_eq!(
                source["fields"][declared.to_string()],
                grammar.fields[&field]
            );
            assert_eq!(expected[1], position);
            assert_eq!(
                table.field_map[&(id, u16::try_from(position).unwrap())],
                field.0
            );
            fields += 1;
        }
    }
    assert_eq!(positions.values().sum::<usize>(), ids.len());
    assert_eq!(positions.len(), source["rules"].as_object().unwrap().len());
    assert_eq!(table.field_map.len(), fields);
    assert!(fields > 0 && empty_rules > 0);
    eprintln!(
        "{} rules, {empty_rules} empty, {fields} field edges",
        ids.len()
    );
}
