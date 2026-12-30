# Getting Started with Adze

This guide shows how to add Adze to a Rust crate and write a grammar for it.
If you want to run a generated project first, start with
[Build your first parser](./quickstart-10-minutes.md).

## Table of Contents

1. [Quick Start](#quick-start)
2. [Basic Concepts](#basic-concepts)
3. [Parse a list of services](#parse-a-list-of-services)
4. [Working Examples](#working-examples)
5. [Common Patterns](#common-patterns)
6. [Troubleshooting](#troubleshooting)

## Quick Start

This example builds a library that parses a number into a Rust struct.

Use Rust 1.95.0 or newer for this crate. A sibling crate does not inherit the
Adze checkout's toolchain file, so make sure your own Cargo uses that version
before continuing. For example, with rustup you can select it for a command
with `cargo +1.95.0`. Rust also needs a native linker to build the crate.

### Installation

Create a library next to a checkout named `adze-swarm`. From their parent
folder, run:

```bash
cargo new --lib number-parser
cd number-parser
```

Keep the generated `[package]` section in `Cargo.toml` and replace its empty
`[dependencies]` table with the tables below. Adjust the two paths if your
checkout is elsewhere.

```toml
[dependencies]
adze = { path = "../adze-swarm/runtime", default-features = false }

[build-dependencies]
adze-tool = { path = "../adze-swarm/tool" }

[features]
default = ["pure-rust"]
pure-rust = ["adze/pure-rust"]
```

Create `build.rs`:

```rust
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rustc-check-cfg=cfg(adze_unsafe_attrs)");
    adze_tool::try_build_parsers(&PathBuf::from("src/lib.rs"))?;
    Ok(())
}
```

### Create a simple grammar

Create `src/lib.rs`:

```rust
#[adze::grammar("my_lang")]
pub mod grammar {
    #[adze::language]
    pub struct Program {
        // The type String automatically extracts the matched text
        #[adze::leaf(pattern = r"\d+")]
        pub number: String,
    }
}

#[cfg(test)]
mod tests {
    use super::grammar;

    #[test]
    fn test_parse() {
        let program = grammar::parse("42").expect("decimal number");
        assert_eq!(program.number, "42");
    }
}
```

### Run the test

```bash
cargo test
```

The test checks that `grammar::parse("42")` returns a `Program` with `number`
set to the string `"42"`.

## Basic Concepts

A grammar is a Rust module with a name. Adze reads the attributes during
the build and generates parser functions in that module.

- Mark exactly one struct or enum with `#[adze::language]`. This root is
  the value you get from `parse` on success.
- Define other structs and enums inside the same module. Fields in a struct
  describe a sequence. Variants in an enum describe alternatives.
- Define a token with `#[adze::leaf]`. Use `text` for a literal and
  `pattern` for a supported regular expression. A `String` field can keep
  the matched text, as in the number parser.

## Parse a list of services

Take the next step with `api:80, worker:8080`. The syntax has punctuation,
a list of records and a port that must fit in a `u16`.

Append the following block to `src/lib.rs`, **outside** the first module
and its tests. It defines a second grammar with its own name and root.
You can also use this block alone with the same `Cargo.toml` and `build.rs`.

<!-- ANCHOR: services -->
```rust
#[adze::grammar("services")]
pub mod services {
    #[adze::language]
    #[derive(Debug, PartialEq)]
    pub struct Services {
        #[adze::repeat(non_empty = true)]
        #[adze::delimited(#[adze::leaf(text = ",")] ())]
        pub entries: Vec<Service>,
    }

    #[derive(Debug, PartialEq)]
    pub struct Service {
        #[adze::leaf(pattern = r"[a-zA-Z_][a-zA-Z0-9_]*", transform = |s| s.to_owned())]
        pub name: String,
        #[adze::leaf(text = ":")]
        _colon: (),
        #[adze::leaf(pattern = r"[0-9]+", try_transform = |s| s.parse::<u16>())]
        pub port: u16,
    }

    #[adze::extra]
    #[allow(dead_code)]
    struct Whitespace {
        #[adze::leaf(pattern = r"\s+")]
        _space: (),
    }
}

#[cfg(test)]
mod service_tests {
    use super::services;
    use adze::errors::ParseErrorReason;

    #[test]
    fn parses_services() {
        let input = "api:80, worker:8080";
        let list = services::parse(input).expect("valid list");
        let pairs: Vec<_> = list
            .entries
            .iter()
            .map(|s| (s.name.as_str(), s.port))
            .collect();
        assert_eq!(pairs, [("api", 80), ("worker", 8080)]);

        let spaced = input.replace(':', " : ");
        let again = services::parse(&spaced).expect("spaces around colons");
        assert_eq!(again, list);
    }

    #[test]
    fn rejects_missing_separators() {
        assert!(services::parse("api:80 worker:8080").is_err());
        assert!(services::parse("api 80").is_err());
    }

    #[test]
    fn reports_port_overflow() {
        let input = "api:65536";
        let errors = services::parse(input).expect_err("outside u16");
        let first = errors.first().expect("conversion diagnostic");
        assert!(matches!(
            first.reason,
            ParseErrorReason::ConversionFailed(_)
        ));
        assert_eq!(first.byte_span(), 4..9);
        assert_eq!(&input[first.byte_span()], "65536");
    }
}
```
<!-- ANCHOR_END: services -->

Run the library tests again from `number-parser`.

```bash
cargo test --lib
```

With both grammars in the file, all four tests should pass. The new ones
check the two entries in order, a missing comma or colon, and numeric
overflow. In `parses_services`, change `worker:8080` to `worker:443` in
`input`. Run `cargo test --lib`. The assertion should fail until you change
the expected worker port to `443` too. Run the tests again after that edit.

## Working Examples

From the Adze checkout, try these complete examples.

```bash
cargo test --locked --manifest-path examples/cookbook/Cargo.toml --lib arithmetic
cargo test --locked --manifest-path samples/config-dsl/Cargo.toml --test contract
```

The [arithmetic recipe](../reference/parser-cookbook.md#arithmetic-with-precedence)
checks that multiplication binds more tightly than addition. The
[configuration sample](../../samples/config-dsl/README.md) adds optional
fields and comments. Its tests distinguish a missing timeout from an
explicit zero.

## Common Patterns

| Goal | Use |
| --- | --- |
| Accept punctuation without storing its text | `#[adze::leaf(text = ":")]` on a `()` field |
| Keep one or more comma-separated values | `Vec<T>` with `repeat(non_empty = true)` and `delimited` |
| Convert digits to a number that can overflow | `try_transform` with a closure returning `Result` |
| Ignore spaces between tokens | A type marked `#[adze::extra]` that matches whitespace |
| Get the syntax tree, diagnostics or byte ranges | `parse_document` with the same input |

See the [grammar examples](../reference/grammar-examples.md) for a walk
through these choices.

## Troubleshooting

- **Generation reports a duplicate language root.** Leave `#[adze::language]`
  on the return type only. In `services` that is `Services`. Remove the
  attribute from `Service`. If the same type has two root annotations,
  remove the second one. Rerun `cargo test --lib`.
- **Generation rejects a regular expression.** Find the token and pattern
  in the [lexer error](../reference/diagnostics-and-recovery.md#lexer-errors-during-generation).
  Use a supported character class or split the shape into smaller tokens.
- **Input fails at a space or delimiter.** Check the `Whitespace` extra,
  the order of fields and the separator. In the example, a space cannot
  replace a comma.
- **A keyword such as `true` is read as a name.** Give the keyword a
  type of its own at the top of the module, above every type that uses the
  name. See
  [fixed tokens and identifiers](../reference/parser-cookbook.md#fixed-tokens-and-identifiers).
- **The input matches but conversion fails.** The port must be in
  `0..=65535`. Print `first.display_with_source(input)` to show the original
  line and a caret under the offending digits.

For tooling, read [Diagnostics and recovery](../reference/diagnostics-and-recovery.md).
For a generated command-line project, follow [Build your first parser](quickstart-10-minutes.md).
