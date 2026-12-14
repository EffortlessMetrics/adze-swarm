use adze_ir::{FieldId, Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};
use sha2::{Digest, Sha256};
use std::path::Path;

fn generated_sources(directory: &Path) -> Vec<serde_json::Value> {
    let mut pending = vec![directory.to_path_buf()];
    let mut sources = Vec::new();
    while let Some(path) = pending.pop() {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                sources.push(path);
            }
        }
    }
    sources.sort();
    sources
        .into_iter()
        .map(|path| {
            let bytes = std::fs::read(&path).unwrap();
            serde_json::json!({
                "path": path.strip_prefix(directory).unwrap().to_string_lossy(),
                "sha256": format!("{:x}", Sha256::digest(&bytes)),
            })
        })
        .collect()
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo::rustc-cfg=adze_unsafe_attrs");
    println!("cargo::rerun-if-changed=src/lib.rs");
    let source = Path::new("src/lib.rs");
    let annotated = adze_tool::generate_grammars(source).unwrap();
    adze_tool::build_parsers(&source.to_path_buf());

    let mut grammar = Grammar::new("occurrence_ir_repeat_baseline".into());
    grammar.start_symbol = Some(SymbolId(10));
    for (id, name, pattern) in [
        (1, "letter", TokenPattern::Regex("[a-z]".into())),
        (2, "open", TokenPattern::String("[".into())),
        (3, "close", TokenPattern::String("]".into())),
    ] {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: name.into(),
                pattern,
                fragile: false,
            },
        );
    }
    grammar
        .rule_names
        .insert(SymbolId(10), "source_file".into());
    grammar.rule_names.insert(SymbolId(11), "item".into());
    grammar.fields.insert(FieldId(1), "items".into());
    grammar.add_rule(Rule {
        lhs: SymbolId(10),
        rhs: vec![
            Symbol::Terminal(SymbolId(2)),
            Symbol::Repeat(Box::new(Symbol::NonTerminal(SymbolId(11)))),
            Symbol::Terminal(SymbolId(3)),
        ],
        fields: vec![(FieldId(1), 1)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(0),
    });
    grammar.add_rule(Rule {
        lhs: SymbolId(11),
        rhs: vec![Symbol::Terminal(SymbolId(1))],
        fields: vec![],
        precedence: None,
        associativity: None,
        production_id: ProductionId(1),
    });
    let source_ir = serde_json::to_value(&grammar).unwrap();
    grammar.normalize();
    let normalized_ir = serde_json::to_value(&grammar).unwrap();
    let generated = adze_tool::pure_rust_builder::build_parser(
        grammar,
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )
    .expect("generate the explicit IR repeat baseline");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("ir_repeat.rs"), generated.parser_code).unwrap();

    // Non-empty (`RepeatOne`) sibling baseline: the same bracketed shape,
    // but the whole repetition requires at least one item. The base
    // alternative holds exactly one item, so zero targets stay impossible.
    let mut grammar_one = Grammar::new("occurrence_ir_repeat_one_baseline".into());
    grammar_one.start_symbol = Some(SymbolId(10));
    for (id, name, pattern) in [
        (1, "letter", TokenPattern::Regex("[a-z]".into())),
        (2, "open", TokenPattern::String("[".into())),
        (3, "close", TokenPattern::String("]".into())),
    ] {
        grammar_one.tokens.insert(
            SymbolId(id),
            Token {
                name: name.into(),
                pattern,
                fragile: false,
            },
        );
    }
    grammar_one
        .rule_names
        .insert(SymbolId(10), "source_file".into());
    grammar_one.rule_names.insert(SymbolId(11), "item".into());
    grammar_one.fields.insert(FieldId(1), "items".into());
    grammar_one.add_rule(Rule {
        lhs: SymbolId(10),
        rhs: vec![
            Symbol::Terminal(SymbolId(2)),
            Symbol::RepeatOne(Box::new(Symbol::NonTerminal(SymbolId(11)))),
            Symbol::Terminal(SymbolId(3)),
        ],
        fields: vec![(FieldId(1), 1)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(0),
    });
    grammar_one.add_rule(Rule {
        lhs: SymbolId(11),
        rhs: vec![Symbol::Terminal(SymbolId(1))],
        fields: vec![],
        precedence: None,
        associativity: None,
        production_id: ProductionId(1),
    });
    let source_ir_one = serde_json::to_value(&grammar_one).unwrap();
    grammar_one.normalize();
    let normalized_ir_one = serde_json::to_value(&grammar_one).unwrap();
    let generated_one = adze_tool::pure_rust_builder::build_parser(
        grammar_one,
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )
    .expect("generate the explicit IR repeat-one baseline");
    std::fs::write(out.join("ir_repeat_one.rs"), generated_one.parser_code).unwrap();

    // Mixed-carrier baseline: one owner carries a fielded repetition plus a
    // sibling fielded optional. This is the generated-transport composition
    // for #1187's occurrence carriers (no optimizer involvement here; the
    // left-recursion-split form is proved at the CompleteIR boundary).
    let mut grammar_mixed = Grammar::new("occurrence_ir_repeat_optional_baseline".into());
    grammar_mixed.start_symbol = Some(SymbolId(10));
    for (id, name, pattern) in [
        (1, "letter", TokenPattern::Regex("[a-z]".into())),
        (2, "open", TokenPattern::String("[".into())),
        (3, "close", TokenPattern::String("]".into())),
        (4, "bang", TokenPattern::String("!".into())),
        (5, "mark", TokenPattern::String("?".into())),
    ] {
        grammar_mixed.tokens.insert(
            SymbolId(id),
            Token {
                name: name.into(),
                pattern,
                fragile: false,
            },
        );
    }
    grammar_mixed
        .rule_names
        .insert(SymbolId(10), "source_file".into());
    grammar_mixed.rule_names.insert(SymbolId(11), "item".into());
    grammar_mixed.rule_names.insert(SymbolId(12), "note".into());
    grammar_mixed.fields.insert(FieldId(1), "items".into());
    grammar_mixed.fields.insert(FieldId(2), "note".into());
    grammar_mixed.add_rule(Rule {
        lhs: SymbolId(10),
        rhs: vec![
            Symbol::Terminal(SymbolId(2)),
            Symbol::Repeat(Box::new(Symbol::NonTerminal(SymbolId(11)))),
            Symbol::Optional(Box::new(Symbol::NonTerminal(SymbolId(12)))),
            Symbol::Terminal(SymbolId(3)),
        ],
        fields: vec![(FieldId(1), 1), (FieldId(2), 2)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(0),
    });
    grammar_mixed.add_rule(Rule {
        lhs: SymbolId(11),
        rhs: vec![Symbol::Terminal(SymbolId(1))],
        fields: vec![],
        precedence: None,
        associativity: None,
        production_id: ProductionId(1),
    });
    grammar_mixed.add_rule(Rule {
        lhs: SymbolId(12),
        rhs: vec![Symbol::Terminal(SymbolId(4)), Symbol::Terminal(SymbolId(5))],
        fields: vec![],
        precedence: None,
        associativity: None,
        production_id: ProductionId(2),
    });
    grammar_mixed.normalize();
    let mixed_normalized_ir = serde_json::to_value(&grammar_mixed).unwrap();
    let generated_mixed = adze_tool::pure_rust_builder::build_parser(
        grammar_mixed,
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )
    .expect("generate the mixed repeat/optional baseline");
    std::fs::write(
        out.join("ir_repeat_optional.rs"),
        generated_mixed.parser_code,
    )
    .unwrap();

    let origins = serde_json::json!({
        "annotated_source": annotated,
        "repeat_source_ir": source_ir,
        "repeat_normalized_ir": normalized_ir,
        "repeat_one_source_ir": source_ir_one,
        "repeat_one_normalized_ir": normalized_ir_one,
        "repeat_optional_normalized_ir": mixed_normalized_ir,
        "generated_rust": generated_sources(&out),
    });
    std::fs::write(
        out.join("origin-inputs.json"),
        serde_json::to_vec_pretty(&origins).unwrap(),
    )
    .unwrap();
}
