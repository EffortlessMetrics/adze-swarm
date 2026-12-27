//! Generated lexical helpers are private. A shared shift at one choice
//! must never merge existing declarations or lose a physical field.
use adze_ir::{Grammar, Symbol, TokenPattern};
use adze_tool::grammar_js::{GrammarJsConverter, from_json};
use serde_json::Value;
use std::{collections::BTreeSet, path::Path};

fn lower(json: &Value) -> anyhow::Result<Grammar> {
    let grammar = GrammarJsConverter::new(from_json(json)?).convert()?;
    grammar.validate()?;
    Ok(grammar)
}

#[test]
fn common_shift_preserves_each_unit_token_and_binding() -> anyhow::Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/native_dense_actions/shared_patterns.rs");
    let fixtures = adze_tool::generate_grammars(&path)?;
    assert_eq!(fixtures.len(), 4);
    for source in &fixtures {
        let grammar = lower(source)?;
        if source["name"] == "mixed_labels" {
            let pair = grammar.find_symbol_by_name("Pair").unwrap();
            let rule = &grammar.rules[&pair][0];
            assert_eq!(rule.fields.len(), 2);
            assert_eq!(rule.fields[0].0, rule.fields[1].0);
            assert_eq!((rule.fields[0].1, rule.fields[1].1), (0, 1));
            continue;
        }
        let owner = grammar.find_symbol_by_name("Pick").unwrap();
        let rules = &grammar.rules[&owner];
        assert_eq!(rules.len(), 2);
        let named = source["name"] == "shared_named";
        let position = usize::from(named);
        let Symbol::Terminal(shared) = rules[0].rhs[position] else {
            panic!("expected inline pattern in {:?}", rules[0].rhs);
        };
        assert_eq!(rules[1].rhs[position], Symbol::Terminal(shared));
        assert_ne!(rules[0].rhs.last(), rules[1].rhs.last());
        if named {
            for (rule, expected) in rules
                .iter()
                .zip([["open", "number", "plus"], ["open", "amount", "minus"]])
            {
                let fields: Vec<_> = rule
                    .fields
                    .iter()
                    .map(|(field, slot)| (*slot, grammar.fields[field].as_str()))
                    .collect();
                assert_eq!(fields, expected.into_iter().enumerate().collect::<Vec<_>>());
            }
        }
        let mut ids = BTreeSet::new();
        for (name, token) in source["wrapper_token_relations"].as_object().unwrap() {
            if token != "_/[0-9]+/" {
                continue;
            }
            let wrapper = grammar.find_symbol_by_name(name).unwrap();
            let backing = grammar.wrapper_token_for(wrapper).unwrap();
            assert_eq!(grammar.rules[&wrapper].len(), 1);
            assert_eq!(grammar.rules[&wrapper][0].rhs, [Symbol::Terminal(backing)]);
            assert_eq!(
                grammar.tokens[&backing].pattern,
                TokenPattern::Regex("[0-9]+".into())
            );
            assert!(ids.insert(backing));
        }
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&shared));
    }
    Ok(())
}

fn pair(first: &str, second: &str, left: &str, right: &str) -> anyhow::Result<Value> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("src.rs");
    std::fs::write(
        &path,
        format!(
            r#"
        #[adze::grammar("split")]
        mod split {{
            #[adze::language]
            pub enum Pick {{
                A({first}, #[adze::leaf(text = "{left}")] ()),
                B({second}, #[adze::leaf(text = "{right}")] ()),
            }}
        }}
    "#
        ),
    )?;
    let mut sources = adze_tool::generate_grammars(&path)?;
    assert_eq!(sources.len(), 1);
    Ok(sources.pop().unwrap())
}

#[test]
fn unrelated_sites_do_not_share_declared_symbols() -> anyhow::Result<()> {
    let digits = r#"#[adze::leaf(pattern = "[0-9]+")] ()"#;
    for (a, b, x, y) in [
        (digits, digits, "+", "+"),
        (digits, digits, "+", "++"),
        (digits, r#"#[adze::leaf(pattern = "[a-z]+")] ()"#, "+", "-"),
        (digits, r#"#[adze::leaf(text = "_/[0-9]+/")] ()"#, "+", "-"),
        (
            digits,
            r#"#[adze::word] #[adze::leaf(pattern = "[0-9]+")] ()"#,
            "+",
            "-",
        ),
    ] {
        let source = pair(a, b, x, y)?;
        let choice = &source["rules"]["Pick"]["members"];
        let at = |arm: usize| {
            choice[arm]["members"][0]["content"]["name"]
                .as_str()
                .unwrap()
        };
        assert_ne!(at(0), at(1), "{source}");
        let grammar = lower(&source)?;
        let owner = grammar.find_symbol_by_name("Pick").unwrap();
        let rules = &grammar.rules[&owner];
        assert_eq!(rules.len(), 2);
        assert_ne!(rules[0].rhs[0], rules[1].rhs[0], "{source}");
    }
    Ok(())
}

#[cfg(feature = "build_parsers")]
#[test]
fn generated_sources_still_build_in_the_c_generator() -> anyhow::Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/native_dense_actions/shared_patterns.rs");
    let fixtures = adze_tool::generate_grammars(&path)?;
    assert_eq!(fixtures.len(), 4);
    for source in &fixtures {
        let (name, output) = tree_sitter_generate::generate_parser_for_grammar(
            &serde_json::to_string(source)?,
            Some((0, 25, 1)),
        )?;
        assert_eq!(name, source["name"]);
        assert!(output.contains(&format!("tree_sitter_{name}(")));
    }
    Ok(())
}

#[test]
fn a_later_declaration_cannot_replace_the_shared_matcher() -> anyhow::Result<()> {
    let choice = r#"
        #[adze::language]
        pub enum Pick {
            A { #[adze::leaf(pattern = "[0-9]+")] number: (), #[adze::leaf(text = "+")] sign: () },
            B { #[adze::leaf(pattern = "[0-9]+")] number: (), #[adze::leaf(text = "-")] sign: () },
        }
    "#;
    let colliding = r#"pub struct Pick_A { #[adze::leaf(pattern = "[a-z]+")] number: () }"#;
    for (first, second) in [(choice, colliding), (colliding, choice)] {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("src.rs");
        std::fs::write(
            &path,
            format!(r#"#[adze::grammar("collision")] mod g {{ {first} {second} }}"#),
        )?;
        let options = adze_tool::BuildOptions {
            out_dir: folder
                .path()
                .join("generated")
                .to_string_lossy()
                .into_owned(),
            ..Default::default()
        };
        let output = Path::new(&options.out_dir).join("grammar_collision/parser_collision.rs");
        std::fs::create_dir_all(output.parent().unwrap())?;
        std::fs::write(&output, "unchanged")?;
        let result = adze_tool::build_parser_for_crate(&path, options);
        let Some(error) = result.err() else {
            panic!("colliding generated path Pick_A_number was accepted");
        };
        let detail = format!("{error:#}");
        assert!(
            detail.contains("Pick_A_number") && detail.contains("more than once"),
            "{detail}"
        );
        assert_eq!(std::fs::read_to_string(&output)?, "unchanged");
    }
    Ok(())
}
