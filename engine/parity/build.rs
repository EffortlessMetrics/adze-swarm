//! Compiles the C scanner of the grammars in `Grammar`.

fn main() {
    let scanner = "../../tool/tests/fixtures/upstream_grammar_import/blocks_scanner.c";
    let headers = "../../tools/ts-bridge/ci/vendor";
    println!("cargo::rerun-if-changed={scanner}");
    println!("cargo::rerun-if-changed={headers}");
    for grammar in ["blocks", "forked_blocks"] {
        let mut build = cc::Build::new();
        build.file(scanner).include(headers);
        for function in ["create", "destroy", "scan", "serialize", "deserialize"] {
            let name = |grammar| format!("tree_sitter_{grammar}_external_scanner_{function}");
            if grammar != "blocks" {
                build.define(&name("blocks"), &*name(grammar));
            }
        }
        build.compile(grammar);
    }
}
