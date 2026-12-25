include!("grammar.rs");
mod external_grammar;
fn main() {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    println!("cargo::rustc-cfg=adze_unsafe_attrs");
    let result = adze_tool::pure_rust_builder::build_parser(
        grammar(),
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )
    .expect("generate exact overlapping-lookahead native parser");
    std::fs::write(
        std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("generated.rs"),
        result.parser_code,
    )
    .unwrap();
    let external = adze_tool::pure_rust_builder::build_parser(
        external_grammar::external_grammar(),
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )
    .expect("generate a compressed parser starting with an external token");
    std::fs::write(
        std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("external.rs"),
        external.parser_code,
    )
    .unwrap();
    let grammar = adze_ir::builder::GrammarBuilder::new("boundary")
        .token("a", "a")
        .external("unused")
        .external("end")
        .rule("root", vec!["prefix", "end"])
        .rule("prefix", vec!["a"])
        .start("root")
        .build();
    let result = adze_tool::pure_rust_builder::build_parser(
        grammar,
        adze_tool::pure_rust_builder::BuildOptions::default(),
    )
    .expect("generate a parser that requires external lookahead before reducing a prefix");
    std::fs::write(
        std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("boundary.rs"),
        result.parser_code,
    )
    .unwrap();
}
