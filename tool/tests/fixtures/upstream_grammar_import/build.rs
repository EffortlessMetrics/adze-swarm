//! Import each grammar with Adze and generate the reference with Tree-sitter.
//! The references start from `features.json` and `tokens.json`, which
//! Tree-sitter's own `dsl.js` wrote, so that they do not depend on Adze's
//! evaluator.
use adze_tool::pure_rust_builder::{
    BuildOptions, BuildResult, build_parser_from_grammar_js, build_parser_from_grammar_json,
};
use std::path::{Path, PathBuf};

fn options(out: &Path) -> BuildOptions {
    BuildOptions {
        out_dir: out.display().to_string(),
        emit_artifacts: false,
        compress_tables: true,
    }
}

fn import(grammar: &Path, out: &Path) -> BuildResult {
    println!("cargo::rerun-if-changed={}", grammar.display());
    build_parser_from_grammar_js(grammar, options(out)).unwrap()
}

fn read(path: &str) -> String {
    println!("cargo::rerun-if-changed={path}");
    std::fs::read_to_string(path).unwrap()
}

/// Import a grammar twice, once as it is and once with `edit` as the grammar
/// `forked_NAME`. There, the token behind a word no longer tells two rules
/// apart, so the GLR driver reads it.
fn forked(name: &str, grammar: &str, scanner: &str, edit: (&str, &str), out: &Path) {
    let (grammar, scanner) = (read(grammar), read(scanner));
    let fork = format!("forked_{name}");
    let mut edited = grammar.clone();
    let named = |name: &str| format!("name: '{name}'");
    for (old, new) in [(&*named(name), &*named(&fork)), edit] {
        assert!(edited.contains(old));
        edited = edited.replace(old, new);
    }
    for (name, grammar) in [(name.to_owned(), grammar), (fork, edited)] {
        let directory = out.join(format!("{name}_source"));
        std::fs::create_dir_all(&directory).unwrap();
        let scanner = scanner.replace(
            &format!("tree_sitter_{}", name.trim_start_matches("forked_")),
            &format!("tree_sitter_{name}"),
        );
        std::fs::write(directory.join("scanner.c"), scanner).unwrap();
        let path = directory.join("grammar.js");
        std::fs::write(&path, &grammar).unwrap();
        build_parser_from_grammar_js(&path, options(out)).unwrap();
        let document = adze_tool::grammar_js::evaluate_grammar_js(&grammar).unwrap();
        reference(&name, &document.to_string(), out);
    }
}

/// Build Tree-sitter's own parser from a `grammar.json` document.
fn reference(name: &str, document: &str, out: &Path) {
    let (_, c) =
        tree_sitter_generate::generate_parser_for_grammar(document, Some((0, 25, 10))).unwrap();
    std::fs::create_dir_all(out.join("tree_sitter")).unwrap();
    std::fs::write(out.join("tree_sitter/parser.h"), tree_sitter::PARSER_HEADER).unwrap();
    let parser = out.join(format!("reference_{name}.c"));
    std::fs::write(&parser, c).unwrap();
    cc::Build::new()
        .std("c11")
        .include(out)
        .file(parser)
        .compile(&format!("reference_{name}"));
}

fn main() {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    import(Path::new("features.js"), &out);
    reference("features", &read("features.json"), &out);

    let tokens = import(Path::new("tokens.js"), &out);
    reference("tokens", &read("tokens.json"), &out);
    let from_json =
        build_parser_from_grammar_json(Path::new("tokens.json"), options(&out.join("json")))
            .unwrap();
    assert_eq!(from_json.parser_code, tokens.parser_code);

    import(Path::new("wrapped.js"), &out);
    import(Path::new("openings.js"), &out);
    import(Path::new("scores.js"), &out);
    import(Path::new("spaces.js"), &out);
    import(Path::new("trivia.js"), &out);
    import(Path::new("keywords.js"), &out);
    import(Path::new("reserved.js"), &out);
    import(Path::new("overlap.js"), &out);
    import(Path::new("helpers.js"), &out);
    import(Path::new("renamed.js"), &out);
    import(Path::new("queried.js"), &out);
    import(Path::new("choices.js"), &out);
    import(Path::new("bounds.js"), &out);
    import(Path::new("brackets.js"), &out);
    import(Path::new("joined.js"), &out);
    // These also compile and link the scanner beside the grammar.
    import(Path::new("scanned.js"), &out);
    import(Path::new("readings/grammar.js"), &out);
    import(Path::new("marks/grammar.js"), &out);
    import(Path::new("lines/grammar.js"), &out);
    import(Path::new("parts/grammar.js"), &out);
    import(Path::new("notes/grammar.js"), &out);
    import(Path::new("stacks.js"), &out);
    import(Path::new("behind.js"), &out);
    import(Path::new("twins.js"), &out);
    import(Path::new("lists.js"), &out);
    import(Path::new("strays/grammar.js"), &out);
    import(Path::new("ties.js"), &out);
    import(Path::new("orders.js"), &out);
    import(Path::new("shell/grammar.js"), &out);
    import(Path::new("again/grammar.js"), &out);
    import(Path::new("twigs/grammar.js"), &out);
    import(Path::new("calls/grammar.js"), &out);
    import(Path::new("stars/grammar.js"), &out);
    for (name, path) in [
        ("bounds", "bounds.js"),
        ("keywords", "keywords.js"),
        ("reserved", "reserved.js"),
        ("overlap", "overlap.js"),
        ("openings", "openings.js"),
        ("scores", "scores.js"),
        ("spaces", "spaces.js"),
        ("trivia", "trivia.js"),
        ("helpers", "helpers.js"),
        ("renamed", "renamed.js"),
        ("queried", "queried.js"),
        ("choices", "choices.js"),
        ("scanned", "scanned.js"),
        ("wrapped", "wrapped.js"),
        ("readings", "readings/grammar.js"),
        ("marks", "marks/grammar.js"),
        ("lines", "lines/grammar.js"),
        ("parts", "parts/grammar.js"),
        ("notes", "notes/grammar.js"),
        ("stacks", "stacks.js"),
        ("behind", "behind.js"),
        ("twins", "twins.js"),
        ("lists", "lists.js"),
        ("strays", "strays/grammar.js"),
        ("ties", "ties.js"),
        ("orders", "orders.js"),
        ("shell", "shell/grammar.js"),
        ("again", "again/grammar.js"),
        ("twigs", "twigs/grammar.js"),
        ("calls", "calls/grammar.js"),
        ("stars", "stars/grammar.js"),
    ] {
        let source = read(path);
        let document = adze_tool::grammar_js::evaluate_grammar_js(&source).unwrap();
        reference(name, &document.to_string(), &out);
    }

    // A second rule reads a word and a bracket.
    let marked = (
        "choice($.name, $.call)",
        "choice($.name, $.call, seq($.name, '(', '!', ')'))",
    );
    forked(
        "blocks",
        "blocks/grammar.js",
        "blocks/scanner.c",
        marked,
        &out,
    );
    let pair = ("$.item, '=', $.item", "$.item, ':', $.item");
    forked("comments", "comments.js", "comments.c", pair, &out);
    let angle = ("$.right, ':', '>'", "$.right, '>', ':'");
    forked(
        "breaks",
        "breaks/grammar.js",
        "breaks/scanner.c",
        angle,
        &out,
    );

    let colon = ("$.right, '>'", "$.right, ':', '>'");
    forked(
        "tails",
        "tails/grammar.js",
        "tails/scanner.c",
        colon,
        &out,
    );

    // The test passes the grammar.js files of the published crates.
    println!("cargo::rerun-if-env-changed=UPSTREAM_JSON");
    import(Path::new(&std::env::var_os("UPSTREAM_JSON").unwrap()), &out);
    if std::env::var_os("CARGO_FEATURE_GO").is_some() {
        println!("cargo::rerun-if-env-changed=UPSTREAM_GO");
        import(Path::new(&std::env::var_os("UPSTREAM_GO").unwrap()), &out);
    }
}
