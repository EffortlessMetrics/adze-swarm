# Adze

[![crates.io](https://img.shields.io/crates/v/adze)](https://crates.io/crates/adze)
[![docs.rs](https://img.shields.io/docsrs/adze)](https://docs.rs/adze)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)

Write a grammar as Rust types, and get a parser that returns those types.

When you change the syntax of a language, you need to keep its grammar and the
Rust types your application reads in sync. Adze puts the grammar rules on those
Rust types. Cargo generates the parser at build time, and `grammar::parse`
returns values of the types you defined.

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

Call the generated parser from your code:

```rust
let expr = grammar::parse("1 + 2 * 3").expect("valid arithmetic");
```

The value is `Add(Number(1), (), Mul(Number(2), (), Number(3)))`: `*` has the
higher level, so it binds tighter than `+`. Input that doesn't fit gives errors
with a position and the tokens that were expected:

```text
unexpected token "@", expected one of: number at 1:5 (bytes 4..5)
1 + @
    ^
```

## Try the starter

You need Rust 1.95.0 or newer and a linker, such as the one that comes with GCC,
Xcode's command line tools or the Visual Studio C++ build tools.

```bash
cargo install adze-cli --locked
adze init calc
cd ./calc
cargo test
cargo run --quiet --example parse -- "1 + 2 * 3"
```

```text
Add(Number(1), (), Mul(Number(2), (), Number(3)))
```

The project contains the grammar above, a build script, an example and tests.
Edit `src/grammar.rs` and run `cargo test` again to change the language.
[Build your first parser](./docs/tutorials/quickstart-10-minutes.md) explains each
file. The [crates.io install receipt for 0.10.0](./docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/published.txt)
covers Linux x86_64. Windows and macOS were not tested. To use unreleased changes, [work from a checkout](./docs/tutorials/quickstart-10-minutes.md#work-from-a-checkout).

## Use Adze in an existing crate

Merge these entries into your `Cargo.toml`. If your crate already has default
features, keep them and add `"pure-rust"`, which tells the build script to
generate the parser in Rust.

```toml
[dependencies]
adze = "0.11.0"

[build-dependencies]
adze-tool = "0.11.0"

[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
```

Add a `build.rs` pointing to the file that contains your `#[adze::grammar]` module:

```rust
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    // src/lib.rs for library crates, src/main.rs for binary crates
    adze_tool::try_build_parsers(&PathBuf::from("src/lib.rs"))?;
    Ok(())
}
```

Put the grammar module above in `src/lib.rs`. Use `src/main.rs` in the build
script if the grammar is defined in a binary crate's entry point instead.

Use `try_transform` when converting a token can fail. In this grammar,
`2147483648` matches the digit pattern but is too large for `i32`, so parsing it
returns a conversion error for that token.

Already using Adze? [Upgrade your parser](./docs/how-to/upgrade-a-parser.md)
to check the new runtime and build tool against your existing grammar and tests.

## Is Adze a good fit?

Adze fits a configuration format, query language or small programming language
that you read into your own Rust types. You describe operators with precedence
levels instead of writing the recursion yourself. The same grammar also gives you
a syntax tree with byte ranges, for tools that need more than the value.

Another tool may suit you better:

- **A small or binary format, or streamed input:** a parser combinator library
  such as [winnow](https://crates.io/crates/winnow) needs no build script. Adze
  reads the whole input as text.
- **Syntax highlighting for an existing language:** the
  [Tree-sitter](https://tree-sitter.github.io/tree-sitter/) runtime and its
  published grammars are the established choice. Adze can
  [import a Tree-sitter grammar](./docs/how-to/import-a-tree-sitter-grammar.md)
  from Cargo, without Node.js or the `tree-sitter` command. You get a syntax tree
  for it, not typed values.
- **Rust older than 1.95.0:** Adze does not build there.

## Choose an API

- Use `grammar::parse(source)` when your application needs a typed Rust value.
  In the example above, it returns `Result<Expr, Vec<ParseError>>`.
- Use `grammar::parse_document(source)` when a tool needs syntax nodes, source
  ranges, or diagnostics from a document. This API is **Stabilizing**.

[Which API should I use?](./docs/reference/which-api-should-i-use.md) describes
these paths and the scope of queries and document projections.

## Current status

Adze is at version 0.11.0, so a new minor version can change its API. The
[changelog](./CHANGELOG.md) lists what an upgrade needs.

The Stable core covers typed extraction with the pure-Rust parser for documented
grammar shapes, precedence for expressions like the one above, and core
parse-table serialization. The starter CLI and native document API are Stabilizing. See
[Support tiers](./docs/status/SUPPORT_TIERS.md) for exact scope and proof and
[Known limitations](./docs/reference/known-limitations.md) for gaps.

<details>
<summary>Proof for the Stable capabilities above</summary>

### Stable proof commands

- Typed extraction: `just ci-supported`; `cargo test -p adze --features pure-rust --test typed_ast_contract typed_ast_contract_left_associative_addition -- --exact --nocapture`; `cargo test -p adze --features pure-rust --test typed_ast_contract typed_ast_contract_repeated_parse_is_deterministic -- --exact --nocapture`
- Pure-Rust parser: `just ci-supported`; `cargo test -p adze-cli readme_arithmetic_quickstart_builds_and_runs -- --exact --nocapture`; `cargo test -p adze-cli getting_started_quickstart_builds_parses_and_reports_diagnostics -- --exact --nocapture`; `cargo test -p adze-cli book_quickstart_builds_parses_and_reports_diagnostics -- --exact --nocapture`; `cargo test -p downstream-demo -- --nocapture`; `cargo run -p downstream-demo --quiet`
- Operator precedence: `cargo test -p adze-cli readme_arithmetic_quickstart_builds_and_runs -- --exact --nocapture`; `cargo test -p adze-glr-core --test ambiguity_detection_comprehensive test_precedence_resolves_add_mul -- --exact --nocapture`
- Serialization (core tables): `cargo test -p adze-glr-core --features serialization --doc`; `cargo test -p adze-glr-core --features serialization --test serialization_v9 sv9_complex_precedence_roundtrip -- --exact --nocapture`

</details>

## Documentation

- [Getting started](./docs/tutorials/getting-started.md): wire up a crate and learn the grammar attributes.
- [Troubleshoot setup and parser errors](./book/src/guide/troubleshooting.md) with `adze doctor` and a minimal failing input.
- [Edit a configuration grammar](./samples/config-dsl/README.md) to add a setting, diagnose a build error and test the repair.
- [Grammar examples](./docs/reference/grammar-examples.md): patterns for common constructs.
- [Run the parser cookbook](./docs/reference/parser-cookbook.md) to parse settings, inspect errors and find matches in a document. Check the recipes with `just cookbook`.
- [Architecture](./docs/explanations/architecture.md): how the macro, build tool, and runtime fit together.
- [Documentation index](./docs/README.md) and [navigation](./NAVIGATION.md): guides and references by task.

## Contributing

See [Contributing](./CONTRIBUTING.md), the [developer guide](./docs/DEVELOPER_GUIDE.md),
and the [roadmap](./ROADMAP.md). For the supported-core checks from a checkout,
run `just ci-supported`. Use `just ci-product-stable` to check the
quickstart examples and other Stable canaries.

## License

Adze is licensed under either [Apache-2.0](./LICENSE-APACHE) or
[MIT](./LICENSE-MIT), at your option.

Adze grew out of [rust-sitter](https://github.com/hydro-project/rust-sitter) by
Shadaj Laddad, which is a separate project with its own releases. To move a
grammar from it, see the [migration guide](./book/src/guide/migration.md).

<details>
<summary>Public project badges</summary>

<!-- Public Shields endpoint JSON under badges/ is generated by `cargo xtask badges`; verify with `cargo xtask badges --check`. -->

<p align="center">
  <a href="https://github.com/EffortlessMetrics/adze/actions/workflows/ci.yml"><img src="https://github.com/EffortlessMetrics/adze/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI" /></a>
  <a href="https://codecov.io/gh/EffortlessMetrics/adze"><img src="https://codecov.io/gh/EffortlessMetrics/adze/graph/badge.svg?branch=main" alt="Codecov" /></a>
  <a href="https://github.com/EffortlessMetrics/ripr/blob/main/docs/BADGE_POLICY.md"><img src="https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/EffortlessMetrics/adze/main/badges/ripr-plus.json" alt="ripr+" /></a>
  <a href="https://crates.io/crates/adze"><img src="https://img.shields.io/crates/v/adze" alt="Crates.io" /></a>
  <a href="https://docs.rs/adze"><img src="https://img.shields.io/docsrs/adze" alt="docs.rs" /></a>
  <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%2FApache--2.0-blue" alt="License: MIT OR Apache-2.0" /></a>
</p>

<p align="center">
  <a href="https://github.com/EffortlessMetrics/adze/releases"><img src="https://img.shields.io/github/v/release/EffortlessMetrics/adze?sort=semver&label=release" alt="GitHub release" /></a>
  <a href="https://crates.io/crates/adze"><img src="https://img.shields.io/crates/d/adze.svg?label=crates.io%20downloads" alt="crates.io downloads" /></a>
</p>

</details>
