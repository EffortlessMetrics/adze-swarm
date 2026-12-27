//! Rules that adze generates for fields must not replace other rules.

fn grammar(items: &str) -> Result<serde_json::Value, String> {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("lib.rs");
    let source = format!("#[adze::grammar(\"names\")] mod names {{ {items} }}");
    std::fs::write(&path, source).unwrap();
    let mut grammars = adze_tool::generate_grammars(&path).map_err(|e| format!("{e:#}"))?;
    Ok(grammars.remove(0))
}

const ROW: &str = r##"
    #[adze::language]
    pub struct Row {
        #[adze::leaf(text = "#")]
        value: (),
        #[adze::field("value")]
        #[adze::leaf(text = "+")]
        second: (),
    }
"##;

#[test]
fn a_label_that_repeats_a_field_name_gets_its_own_rule() {
    let rules = &grammar(ROW).unwrap()["rules"];
    assert_eq!(rules["Row_value"]["value"], "#");
    assert_eq!(rules["Row_value_1"]["value"], "+");
    let fields = rules["Row"]["members"].as_array().unwrap();
    for (field, rule) in fields.iter().zip(["Row_value", "Row_value_1"]) {
        assert_eq!(field["name"], "value");
        assert_eq!(field["content"]["name"], rule);
    }
}

#[test]
fn two_declarations_cannot_need_the_same_rule() {
    let named = r#"pub struct Row_value_1(#[adze::leaf(text = "!")] ());"#;
    let entry = r#"pub struct source_file { #[adze::leaf(text = "!")] end: () }"#;
    for (other, name) in [(named, "Row_value_1"), (entry, "source_file")] {
        for items in [format!("{ROW}{other}"), format!("{other}{ROW}")] {
            let error = grammar(&items).unwrap_err();
            assert!(error.contains(&format!("'{name}'")), "{error}");
        }
    }
}

#[test]
fn a_root_named_source_file_replaces_the_entry_rule() {
    let root = r#"#[adze::language] pub struct source_file { #[adze::leaf(text = "!")] end: () }"#;
    let rules = &grammar(root).unwrap()["rules"];
    assert_eq!(rules["source_file"]["type"], "FIELD", "{rules}");
}
