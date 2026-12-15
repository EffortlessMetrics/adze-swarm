use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=src");

    // Use pure-Rust parser generation if the feature is enabled
    // Note: build scripts can't directly check features, so we use an env var set by Cargo
    if env::var("CARGO_FEATURE_PURE_RUST").is_ok() {
        // SAFETY: This is safe in a build script as it runs in a single-threaded context
        unsafe {
            env::set_var("ADZE_USE_PURE_RUST", "1");
        }
    }

    // Edition-aware attribute toggle for generated code
    // Use proper TOML parsing for robust edition detection
    let manifest_path = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("Cargo.toml");
    let manifest_str = fs::read_to_string(&manifest_path).unwrap();
    let manifest: toml::Value = toml::from_str(&manifest_str).expect("Failed to parse Cargo.toml");

    let edition = manifest
        .get("package")
        .and_then(|p| p.get("edition"))
        .and_then(|e| e.as_str());

    if edition == Some("2024") {
        println!("cargo:rustc-cfg=adze_unsafe_attrs");
    }

    // Always tell rustc this cfg is intentional
    println!("cargo:rustc-check-cfg=cfg(adze_unsafe_attrs)");

    // Use lib.rs as the root since that's where the grammar modules are defined
    eprintln!("DEBUG: Building parsers...");
    adze_tool::build_parsers(&PathBuf::from("src/lib.rs"));

    if env::var("CARGO_FEATURE_PURE_RUST").is_ok() {
        let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
        generate_optimized_repeat_fixture(&out_dir);
    }
}

/// Emit a parser generated from an already-optimized grammar (#1472).
///
/// `GrammarOptimizer` rewrites the normalized repeat carrier
/// `H -> H item | base` into an entry plus a self-recursive loop helper and
/// retargets the retained origin. External consumers may optimize before
/// generating, so the generated transport must be able to name both identities
/// instead of assuming the owner slot is the loop helper.
fn generate_optimized_repeat_fixture(out_dir: &PathBuf) {
    use adze_ir::{FieldId, Grammar, ProductionId, Rule, Symbol, SymbolId, Token, TokenPattern};

    // `source_file -> "[" items:letter* note:(bang mark)? "]"`
    let mut grammar = Grammar::new("fielded_repeat_left_recursion".to_string());
    grammar.start_symbol = Some(SymbolId(10));
    grammar
        .rule_names
        .insert(SymbolId(10), "source_file".to_string());
    grammar.rule_names.insert(SymbolId(12), "note".to_string());
    grammar.fields.insert(FieldId(1), "items".to_string());
    grammar.fields.insert(FieldId(2), "note".to_string());
    for (id, name, pattern) in [
        (1, "letter", TokenPattern::Regex("[a-z]".to_string())),
        (2, "open", TokenPattern::String("[".to_string())),
        (3, "close", TokenPattern::String("]".to_string())),
        (4, "bang", TokenPattern::String("!".to_string())),
        (5, "mark", TokenPattern::String("?".to_string())),
    ] {
        grammar.tokens.insert(
            SymbolId(id),
            Token {
                name: name.to_string(),
                pattern,
                fragile: false,
            },
        );
    }
    grammar.add_rule(Rule {
        lhs: SymbolId(10),
        rhs: vec![
            Symbol::Terminal(SymbolId(2)),
            // A leaf repeat item: the producer records the exact token, and
            // the optimizer cannot substitute a unit rule for it.
            Symbol::Repeat(Box::new(Symbol::Terminal(SymbolId(1)))),
            Symbol::Optional(Box::new(Symbol::NonTerminal(SymbolId(12)))),
            Symbol::Terminal(SymbolId(3)),
        ],
        fields: vec![(FieldId(1), 1), (FieldId(2), 2)],
        precedence: None,
        associativity: None,
        production_id: ProductionId(0),
    });
    // Two distinct tokens so the optimizer cannot substitute a unit rule and
    // erase the named node identity the test observes.
    grammar.add_rule(Rule {
        lhs: SymbolId(12),
        rhs: vec![Symbol::Terminal(SymbolId(4)), Symbol::Terminal(SymbolId(5))],
        fields: vec![],
        precedence: None,
        associativity: None,
        production_id: ProductionId(2),
    });
    grammar.normalize();
    adze_ir::GrammarOptimizer::new().optimize(&mut grammar);
    let generated = adze_tool::pure_rust_builder::build_parser(
        grammar,
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )
    .expect("generate the optimized repeat-carrier fixture");
    fs::write(
        out_dir.join("fielded_repeat_left_recursion.rs"),
        generated.parser_code,
    )
    .expect("write the optimized repeat-carrier fixture");
}
