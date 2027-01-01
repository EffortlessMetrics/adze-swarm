# Build your first parser

Create a project with the `adze` command and run the arithmetic parser it
generates. You need Rust 1.95.0 or newer and a native linker, such as the one
that comes with GCC, Xcode's command line tools or the Visual Studio C++ build
tools.

## Create the project

If `calc` already exists, choose an unused project name.

```bash
cargo install adze-cli --locked
adze init calc
cd ./calc
cargo test
cargo run --quiet --example parse -- "1 + 2 * 3"
```

The example prints the parsed expression as a Rust value. The multiplication is
inside the addition because `*` has higher precedence.

```text
Add(Number(1), (), Mul(Number(2), (), Number(3)))
```

The installed command and the project use the Adze release on crates.io. The
[crates.io install receipt for 0.10.0](../release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/published.txt)
covers Linux x86_64. Windows and macOS were not tested. If a step fails, run `adze doctor` in the project.

### Check the files

The generated project contains:

```text
Cargo.toml
build.rs
src/lib.rs
src/grammar.rs
examples/parse.rs
tests/parse.rs
README.md
```

## Read the grammar

Open `src/grammar.rs`. The enum defines the Rust values the parser returns;
the attributes define the tokens and operator precedence. The grammar module
looks like this:

```rust
#[adze::grammar("calc")]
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

From code in the generated project, call the parser like this:

```rust
let expr = calc::grammar::parse("1 + 2 * 3").expect("valid arithmetic");
```

A `Number` contains an `i32`. The `try_transform` runs the conversion after the
token matches; it can report a conversion error if the number is out of range.

## Read a diagnostic

Try a token the grammar doesn't accept:

```bash
cargo run --quiet --example parse -- "1 + @"
```

The example exits with status 1 and prints one diagnostic on standard error.
It points to `@` at bytes `4..5`. The parser treats `@` as standing where a
number belongs, so it doesn't report the missing number separately.

```text
unexpected token "@", expected one of: number at 1:5 (bytes 4..5)
1 + @
    ^
```

The generated tests check the first span using the typed parser:

```rust
let source = "1 + @";
let errors = calc::grammar::parse(source).expect_err("bad input should fail");
let first = errors.first().expect("expected at least one error");

assert_eq!(first.byte_span(), 4..5);
```

For tooling that needs syntax nodes or diagnostics, the generated tests also
show `parse_document`. The document API is **Stabilizing**:

```rust
let document = calc::grammar::parse_document("1 +").expect("document parses recoverably");
assert!(document.tree().has_errors());
assert!(!document.diagnostics().is_empty());
```

## Work from a checkout

To use changes that are not released yet, run the CLI from the root of the
[adze-swarm checkout](https://github.com/EffortlessMetrics/adze-swarm), which
pins Rust 1.95.0, in place of the installed command.

```bash
cargo run -p adze-cli -- init calc
cd ./calc
cargo test
```

This project depends on the runtime and build tool in the checkout, so keep the
checkout in place.

### Put the project outside the checkout

To create `calc` next to the checkout, start at the checkout root and use
this sequence instead. Make sure `../calc` is unused. The
[`--output` option](../../cli/README.md#common-commands) names the parent,
so passing `..` creates `../calc`.

```sh
cargo run --locked -p adze-cli -- init calc --output ..
cd ../calc
cargo +1.95.0 test
cargo +1.95.0 run --quiet --example parse -- "1 + 2 * 3"
```

The sibling directory does not inherit the checkout's toolchain file.
With rustup, use `cargo +1.95.0` there. You can omit `+1.95.0` if Cargo already
uses Rust 1.95.0 or newer. `--output` also accepts an absolute parent directory.
The generated `Cargo.toml` then records absolute paths to the checkout, so
regenerate or edit those two paths if you move the checkout.

### Use the checkout in your own crate

Replace the two dependencies with paths to the runtime and the build tool, here
for a crate next to a checkout named `adze-swarm`. Keep your `[features]` table.

```toml
[dependencies]
adze = { path = "../adze-swarm/runtime", default-features = false }

[build-dependencies]
adze-tool = { path = "../adze-swarm/tool" }
```

## Next steps

- [Getting started](./getting-started.md) covers wiring up a crate and writing
  grammar rules.
- [Which API should I use?](../reference/which-api-should-i-use.md) helps you
  choose between typed values and a document.
- [Support tiers](../status/SUPPORT_TIERS.md) lists the supported surfaces and
  what is still developing.
