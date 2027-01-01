# Import a Tree-sitter grammar

If you already have a `grammar.js`, Adze can build a Rust parser from it. You
don't have to rewrite the rules in Rust. This guide imports the published JSON
grammar, runs a query, and parses again after an edit.

An imported grammar gives you a syntax tree. For typed Rust values, write the
grammar in Rust instead, as in [Getting started](../tutorials/getting-started.md).

## Set up the project

Run `cargo new json-app`. Copy `grammar.js` from the
grammar's repository into the project, next to `Cargo.toml`. For JSON it is
[this file](https://github.com/tree-sitter/tree-sitter-json/blob/v0.24.8/grammar.js).
You don't need Node.js or the `tree-sitter` command. If the file loads others
with `require` or `import`, see [Grammars that load other files](#grammars-that-load-other-files).

```text
json-app/
├── Cargo.toml
├── build.rs
├── grammar.js
└── src/
    └── main.rs
```

Add this to `Cargo.toml`. To use unreleased changes, see
[how to use a checkout](../tutorials/quickstart-10-minutes.md#use-the-checkout-in-your-own-crate).

```toml
[dependencies]
adze = { version = "0.10.0", default-features = false, features = ["pure-rust", "query"] }

[build-dependencies]
adze-tool = "0.10.0"

# Without these, building a large grammar takes minutes.
[profile.dev.build-override]
opt-level = 2
[profile.release.build-override]
opt-level = 2
```

Most programming languages also need the `glr` feature. Tree-sitter follows
several readings at once where a grammar has conflicts, and Adze does so only with
`glr`. The build prints a warning if your grammar needs it and the feature is
missing. JSON doesn't.

The steps for JSON, for a scanner and for `grammar.json` files work with 0.10.0.
The build warnings in this guide, and building from JavaScript files that use
`import`, `export` or other newer syntax, describe the next release. 0.10.0 loads
files only with `require`. The [changelog](../../CHANGELOG.md#unreleased) lists
what the next release adds.

Create `build.rs`. Cargo runs it again when the grammar changes.

```rust
use adze_tool::pure_rust_builder::{BuildOptions, build_parser_from_grammar_js};
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed=grammar.js");
    build_parser_from_grammar_js(Path::new("grammar.js"), BuildOptions::default())?;
    Ok(())
}
```

## Parse, query and edit

Replace `src/main.rs`. The generated file is named after the grammar: the `json`
in both places is the `name` in `grammar.js`.

```rust
use adze::document::{AdzeDocument, ParseOptions, ParseOutcome, SourceEdit};
use adze::query::compile_query_for_document;
use std::error::Error;

// The generated module has more functions than one program uses.
#[allow(dead_code)]
mod grammar {
    include!(concat!(env!("OUT_DIR"), "/grammar_json/parser_json.rs"));
}

/// Print each captured node with the name of its capture.
fn print_captures(document: &AdzeDocument, pattern: &str) -> Result<(), Box<dyn Error>> {
    let query = compile_query_for_document(pattern, document)?;
    let names = query.capture_names();
    for found in query.matches_document(document)? {
        for capture in found.captures {
            let node = document.tree().node(capture.node_id).ok_or("no such node")?;
            println!("@{} {}", names[capture.index as usize], node.utf8_text()?);
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let source = r#"{"name": "adze", "tags": [1, 2, true]}"#;
    let document = grammar::parse_document(source).map_err(|errors| format!("{errors:?}"))?;
    if document.outcome() != ParseOutcome::Complete {
        for diagnostic in document.diagnostics() {
            eprintln!("{}", diagnostic.display_with_source(source));
        }
        return Err("the input has syntax errors".into());
    }
    print_captures(&document, "(pair key: (string) @key) (number) @value")?;

    // Replace `2` with `[2, 3]` and parse again.
    let start = source.find('2').ok_or("no 2")?;
    let next = source.replacen('2', "[2, 3]", 1);
    let edit = SourceEdit {
        start_byte: start,
        old_end_byte: start + 1,
        new_end_byte: start + "[2, 3]".len(),
    };
    let edited = document
        .reparse(&next, &[edit], ParseOptions::default())
        .map_err(|errors| format!("{errors:?}"))?;
    println!("after the edit:");
    print_captures(&edited, "(array (array (number) @inner))")?;
    Ok(())
}
```

`cargo run` prints:

```text
@key "name"
@key "tags"
@value 1
@value 2
after the edit:
@inner 2
@inner 3
```

Try the program with a mistake, such as `{"name" "adze"}`. It prints the
place and what could stand there:

```text
unexpected token "\"", expected one of: ":" at 1:9 (bytes 8..9)
{"name" "adze"}
        ^
```

The names in a pattern are those of `grammar.js`, so queries written for
Tree-sitter mostly work as they are. That includes the `highlights.scm` files of
the JSON, Java properties, Python, Go and JavaScript grammars. To load one, pass
`include_str!("../highlights.scm")` as the pattern. To color a text, with the
languages inside it, give the texts of `highlights.scm`, `injections.scm` and
`locals.scm` to
[`HighlightLanguage`](../reference/query-compatibility.md#highlight-a-document),
with an empty text for a file that the grammar does not have. See
[Query compatibility](../reference/query-compatibility.md) for what is missing.

`document.tree()` keeps the helper rules that Tree-sitter hides, such as the ones
for repetitions. Skip a node when `is_visible()` is false and go on with its
children. If you have code that walks Tree-sitter trees, the `ts-compat` feature
gives you a [view with the same methods](../reference/migrating-from-tree-sitter.md#tree-and-node-traversal),
and it leaves those rules out.

## Grammars with a scanner

Many grammars come with `src/scanner.c`, for example Python, JavaScript and Java
properties. Copy that file to `src/scanner.c` in your project, along with any
file that it includes from its own repository. You can leave out the
`tree_sitter/` headers. `build.rs` stays the same: it compiles the scanner, links
it and watches it for changes, so you need a C compiler. If a grammar needs a
scanner and the build finds none, it prints a warning.

External scanners are [Experimental](external-scanners.md).

## Grammars that load other files

Some grammars are made of several files. The one for C++ extends the grammar for
C from another repository, and the ones for TypeScript and TSX share a file that
extends JavaScript's. The easiest way is to use the finished `src/grammar.json`
instead, which nearly every grammar repository and every grammar crate on
crates.io has. The parser is the same.

Copy the whole folder of the repository into your project, because a scanner can
include a header from another folder. For TypeScript, these files matter:

```text,ignore
ts-app/
├── Cargo.toml
├── build.rs
├── src/
│   └── main.rs
└── tree-sitter-typescript/
    ├── common/
    │   └── scanner.h
    ├── tsx/
    │   └── src/
    │       ├── grammar.json
    │       └── scanner.c
    └── typescript/
        └── src/
            ├── grammar.json
            └── scanner.c
```

One `build.rs` can build several parsers. Leave out the paths that you don't
need:

```rust,ignore
use adze_tool::pure_rust_builder::{BuildOptions, build_parser_from_grammar_json};
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for grammar in [
        "tree-sitter-typescript/typescript/src/grammar.json",
        "tree-sitter-typescript/tsx/src/grammar.json",
    ] {
        println!("cargo::rerun-if-changed={grammar}");
        build_parser_from_grammar_json(Path::new(grammar), BuildOptions::default())?;
    }
    Ok(())
}
```

Give each parser a module of its own in `src/main.rs`, with the `name` from its
`grammar.json` in both places. Both need the `glr` feature.

```rust,ignore
#[allow(dead_code)]
mod typescript {
    include!(concat!(env!("OUT_DIR"), "/grammar_typescript/parser_typescript.rs"));
}
#[allow(dead_code)]
mod tsx {
    include!(concat!(env!("OUT_DIR"), "/grammar_tsx/parser_tsx.rs"));
}
```

The same steps work for these repositories:

| Language | Grammars, as folders with `src/grammar.json` |
| --- | --- |
| TypeScript | `typescript`, `tsx` |
| C++ | the repository itself |
| PHP | `php` for files with `<?php`, `php_only` for code without it |
| OCaml | `grammars/ocaml`, `grammars/interface` for `.mli` files, `grammars/type` |
| Markdown | `tree-sitter-markdown` for blocks, `tree-sitter-markdown-inline` for the text in them |

Markdown needs both parsers. Parse the file with the first one, and then the text
of each `inline` node with the second.

To build from the JavaScript files, call `build_parser_from_grammar_js` with the
path of `grammar.js`. The packages that it loads must be in `node_modules`, and
their versions must fit. If you have npm, `npm install --ignore-scripts
tree-sitter-typescript` puts the grammar and its base there. Replace the
`rerun-if-changed` line, so that Cargo also watches the files that the grammar
loads:

```rust,ignore
let grammar = adze_tool::grammar_js::evaluate_grammar_js_file(Path::new("grammar.js"))?;
for file in &grammar.files {
    println!("cargo::rerun-if-changed={}", file.display());
}
```

## When something fails

| What you see | What to do |
| --- | --- |
| The build script stops with an error about `grammar.js` | The message names the line or rule. The [compatibility reference](../reference/tree-sitter-compatibility.md#importing-grammarjs) lists what the importer supports. |
| ``cannot find module `...` `` | See [Grammars that load other files](#grammars-that-load-other-files). |
| `scanner.c includes "...", but that file is missing` | Copy the grammar's folders as they are in its repository, as in [Grammars that load other files](#grammars-that-load-other-files). |
| A warning that the grammar has conflicts, or valid input is rejected or gives an unexpected tree | Add `glr` to the features of `adze`. |
| A warning that no scanner was found | Copy the scanner, as in [Grammars with a scanner](#grammars-with-a-scanner). Without it, the parser rejects valid text. |
| `fatal error: ... file not found` from the C compiler | Also copy the header that `scanner.c` includes. |
| The build takes minutes | Check that `opt-level = 2` is under `[profile.dev.build-override]`, and for `cargo build --release` under `[profile.release.build-override]`. Cargo does not optimize build scripts by default in either profile. |
| `couldn't read` or `couldn't find file` with `.../parser_json.rs` | Use the `name` from `grammar.js` in the `include!` path. |
| `adze check` or `adze parse` refuses `grammar.js` | The `adze` command reads grammars written in Rust. Build an imported grammar with `cargo build`. |
| A query returns `UndefinedNodeType` | Compare the name with `document.language().symbols()`. |

Before you replace an existing parser, compare both on your own files. The
[compatibility reference](../reference/tree-sitter-compatibility.md#importing-grammarjs)
shows how close each tested grammar is.
