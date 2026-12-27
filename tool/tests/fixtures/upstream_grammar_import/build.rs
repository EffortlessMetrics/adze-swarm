//! Import each grammar with Adze and generate the reference with Tree-sitter.
//! The reference starts from `features.json`, which Tree-sitter's own
//! `dsl.js` wrote, so that it does not depend on Adze's evaluator.
use adze_tool::pure_rust_builder::{BuildOptions, build_parser_from_grammar_js};
use std::path::{Path, PathBuf};

fn import(grammar: &Path, out: &Path) {
    build_parser_from_grammar_js(
        grammar,
        BuildOptions {
            out_dir: out.display().to_string(),
            emit_artifacts: false,
            compress_tables: true,
        },
    )
    .unwrap();
    println!("cargo::rerun-if-changed={}", grammar.display());
}

fn main() {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    import(Path::new("features.js"), &out);

    println!("cargo::rerun-if-changed=features.json");
    let document = std::fs::read_to_string("features.json").unwrap();
    let (_, c) =
        tree_sitter_generate::generate_parser_for_grammar(&document, Some((0, 25, 10))).unwrap();
    std::fs::create_dir_all(out.join("tree_sitter")).unwrap();
    std::fs::write(out.join("tree_sitter/parser.h"), tree_sitter::PARSER_HEADER).unwrap();
    let parser = out.join("reference.c");
    std::fs::write(&parser, c).unwrap();
    cc::Build::new()
        .std("c11")
        .include(&out)
        .file(parser)
        .compile("reference");

    // The test passes the grammar.js files of the published crates.
    println!("cargo::rerun-if-env-changed=UPSTREAM_JSON");
    import(Path::new(&std::env::var_os("UPSTREAM_JSON").unwrap()), &out);
    if std::env::var_os("CARGO_FEATURE_GO").is_some() {
        println!("cargo::rerun-if-env-changed=UPSTREAM_GO");
        import(Path::new(&std::env::var_os("UPSTREAM_GO").unwrap()), &out);
    }
}
