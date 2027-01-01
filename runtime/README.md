# adze

Write a grammar as Rust types, and get a parser that returns those types.

When syntax changes, the grammar stays beside the Rust types your application
reads. Adze generates a parser at build time from rules on those types.
This crate runs the generated parser and extracts typed Rust values.

```rust
#[adze::grammar("arithmetic")]
pub mod grammar {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub enum Expr {
        Number(
            #[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())]
            i32,
        ),

        #[adze::prec_left(1)]
        Add(Box<Expr>, #[adze::leaf(text = "+")] (), Box<Expr>),

        #[adze::prec_left(2)]
        Mul(Box<Expr>, #[adze::leaf(text = "*")] (), Box<Expr>),
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _ws: (),
    }
}
```

`grammar::parse("1 + 2 * 3")` returns
`Add(Number(1), (), Mul(Number(2), (), Number(3)))`. Errors carry a position and
the tokens that were expected.

## Start a project

You need Rust 1.95.0 or newer and a linker.

```bash
cargo install adze-cli --locked
adze init calc
cd ./calc
cargo test
cargo run --example parse -- "1 + 2 * 3"
```

## Add Adze to your crate

```toml
[dependencies]
adze = "0.11.0"

[build-dependencies]
adze-tool = "0.11.0"

[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
```

Put the grammar above in `src/lib.rs` and add this `build.rs`:

```rust
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    // src/lib.rs for library crates, src/main.rs for binary crates
    adze_tool::try_build_parsers(&PathBuf::from("src/lib.rs"))?;
    Ok(())
}
```

Call `grammar::parse(source)` for typed values, or
`grammar::parse_document(source)` when your tool needs diagnostics and a selected
syntax tree. The document API is Stabilizing. Check the
[support tiers](https://github.com/EffortlessMetrics/adze/blob/main/docs/status/SUPPORT_TIERS.md)
before relying on optional features or adapters.

- [Getting started](https://github.com/EffortlessMetrics/adze/blob/main/docs/tutorials/getting-started.md)
  and [grammar examples](https://github.com/EffortlessMetrics/adze/blob/main/docs/reference/grammar-examples.md)
- [Import a Tree-sitter grammar](https://github.com/EffortlessMetrics/adze/blob/main/docs/how-to/import-a-tree-sitter-grammar.md)
- [Known limitations](https://github.com/EffortlessMetrics/adze/blob/main/docs/reference/known-limitations.md)
- [Changelog](https://github.com/EffortlessMetrics/adze/blob/main/CHANGELOG.md)

## Inspect a value and its source

In the `calc` project from above, save this program as
`examples/inspect.rs` and run `cargo run --example inspect`. It prints `Number(42)`.

```rust
use calc::grammar;

fn main() {
    let source = "42";
    let value = grammar::parse(source).expect("a number");
    assert_eq!(value, grammar::Expr::Number(42));
    println!("{value:?}");

    let doc = grammar::parse_document(source).expect("a document");
    assert_eq!(doc.source_text(), source);
    assert_eq!(doc.outcome().as_str(), "complete");
    assert!(doc.diagnostics().is_empty());
    assert_eq!(doc.tree().root().byte_range(), 0..2);

    assert!(grammar::parse("@").is_err());
    let bad = grammar::parse_document("@").expect("a document with diagnostics");
    assert!(!bad.diagnostics().is_empty());
}
```

A successful `parse_document` can still describe invalid input. Check the
outcome and diagnostics before using its tree. In your own project, replace
`calc::grammar` with the module that defines your grammar.

## Deep input and conversion errors

Use `parse` when you need a typed value. Use `parse_document` followed by
`document.ast::<T>()` when you also need the syntax after a conversion error.
A complete document can still contain a number outside your Rust type's
range or describe a value too deeply nested to construct.

Generated values may have 1,024 levels below the root. A deeper value returns
`ParseErrorReason::RecursionLimit { depth, limit }` with a zero-width byte
range at the first refused conversion. Lists can have more than 256 siblings.
For syntax-only processing, walk the document directly. For fallible leaf
conversions use `try_transform`. Low-level callers should use
`Extract::try_extract`, since the legacy `extract` method panics on failure.

## Inspect the generated language

For low-level parser work, use the static language generated with the
grammar. In application code, prefer the generated `parse` and
`parse_document` functions, which handle engine selection.

In the same starter, save this as `examples/language.rs` and run
`cargo run --example language`. It prints `calc` and checks that the parser
can read an expression using the starter's tables.

```rust
use adze::{Extract, pure_parser::Parser};
use calc::grammar::{self, Expr};

fn main() {
    let name = <Expr as Extract<Expr>>::GRAMMAR_NAME;
    assert_eq!(name, "calc");
    println!("{name}");

    let mut parser = Parser::new();
    parser
        .set_language(grammar::language())
        .expect("compatible tables");
    let result = parser.parse_string("1 + 2 * 3");
    assert!(result.errors.is_empty());
    assert!(result.root.is_some());
}
```

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.
