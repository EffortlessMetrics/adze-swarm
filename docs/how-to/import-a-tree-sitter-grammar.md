# Import a Tree-sitter grammar

If you already have a `grammar.js`, Adze can build a Rust parser from it. You
don't have to rewrite the rules in Rust. This guide imports the published JSON
grammar, runs a query, and parses again after an edit.

An imported grammar gives you a syntax tree. For typed Rust values, write the
grammar in Rust instead, as in [Getting started](../tutorials/getting-started.md).

## Set up the project

Run `cargo new json-app` beside your Adze checkout. Copy `grammar.js` from the
grammar's repository into the project, next to `Cargo.toml`. For JSON it is
[this file](https://github.com/tree-sitter/tree-sitter-json/blob/v0.24.8/grammar.js).
You don't need Node.js or the `tree-sitter` command.

```text
json-app/
├── Cargo.toml
├── build.rs
├── grammar.js
└── src/
    └── main.rs
```

Add this to `Cargo.toml`. Adjust the paths if your checkout is elsewhere.

```toml
[dependencies]
adze = { path = "../adze-swarm/runtime", default-features = false, features = ["pure-rust", "query"] }

[build-dependencies]
adze-tool = { path = "../adze-swarm/tool" }

# Without these, building a large grammar takes minutes.
[profile.dev.build-override]
opt-level = 2
[profile.release.build-override]
opt-level = 2
```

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

The names in a pattern are those of `grammar.js`, so queries written for
Tree-sitter mostly work as they are. That includes the `highlights.scm` files of
the JSON, Java properties, Python, Go and JavaScript grammars. To load one, pass
`include_str!("../highlights.scm")` as the pattern. See
[Query compatibility](../reference/query-compatibility.md) for what is missing.

`document.tree()` keeps the helper rules that Tree-sitter hides, such as the ones
for repetitions. Skip a node when `is_visible()` is false and go on with its
children. If you have code that walks Tree-sitter trees, the `ts-compat` feature
gives you a [view with the same methods](../reference/migrating-from-tree-sitter.md#tree-and-node-traversal),
and it leaves those rules out.

## Grammars with a scanner

Many grammars come with `src/scanner.c`, for example Python, JavaScript and Java
properties. Copy that file to `src/scanner.c` in your project, along with any
file that it includes from its own repository. `build.rs` stays the same: it
compiles the scanner and links it, so you need a C compiler. Add a line so that
Cargo also notices changes to the scanner:

```rust,ignore
println!("cargo::rerun-if-changed=src/scanner.c");
```

External scanners are [Experimental](external-scanners.md).

## When something fails

| What you see | What to do |
| --- | --- |
| The build script stops with an error about `grammar.js` | The message names the line or rule. The [compatibility reference](../reference/tree-sitter-compatibility.md#importing-grammarjs) lists what the importer supports. |
| Valid input is rejected or gives an unexpected tree | The grammar may have conflicts, where Tree-sitter follows several readings at once. Adze does this only with the `glr` feature. Print `build_stats.conflict_cells` from the result of `build_parser_from_grammar_js`. If it is not 0, add `glr` to the features of `adze`. Python and JavaScript need it. |
| The build takes minutes | Check that `opt-level = 2` is under `[profile.dev.build-override]`, and for `cargo build --release` under `[profile.release.build-override]`. Cargo does not optimize build scripts by default in either profile. |
| `couldn't read .../parser_json.rs` | Use the `name` from `grammar.js` in the `include!` path. |
| A query returns `UndefinedNodeType` | Compare the name with `document.language().symbols()`. |

Before you replace an existing parser, compare both on your own files. The
[compatibility reference](../reference/tree-sitter-compatibility.md#importing-grammarjs)
shows how close each tested grammar is.
