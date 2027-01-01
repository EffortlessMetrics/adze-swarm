# How Adze builds and runs a parser

The [arithmetic application](../../samples/downstream-demo/) defines a number,
addition and multiplication in a Rust enum. The compiler needs to know how
to build an `Expr`. The parser needs to know how to recognize one in text.
Both get that information from the [same grammar](../../samples/downstream-demo/src/lib.rs).

## System architecture

```mermaid
flowchart TD
    types["Annotated Rust types"] --> build["build.rs and adze-tool"]
    types --> macros["adze-macro"]
    build --> tables["Grammar, lexer and parse tables"]
    tables --> generated["Generated Rust module in OUT_DIR"]
    generated --> compiled["Compiled grammar module"]
    macros --> compiled
    compiled --> typed["grammar::parse"]
    compiled --> document["grammar::parse_document"]
    typed --> value["Expr or parse errors"]
    document --> syntax["AdzeDocument or parse errors"]
    syntax --> views["Source ranges, diagnostics and queries"]
    syntax --> extract["Typed extraction from the document"]
    extract --> value
```

## Core components

### During the build

1. Cargo runs the application's [build script](../../samples/downstream-demo/build.rs).
   It calls `adze_tool::build_parsers` with `src/lib.rs`. The
   [sample manifest](../../samples/downstream-demo/Cargo.toml) enables its
   `pure-rust` feature by default and forwards it to `adze/pure-rust`.
2. The [build tool](../../tool/src/build_parsers/pure_rust.rs) reads the
   grammar source and tells Cargo which inputs to watch. It lowers the
   grammar into the intermediate representation in `adze-ir`.
   [Normalization](symbol-normalization.md) explains how the parser generator
   handles optional and repeated symbols.
3. The [generation pipeline](../../tool/src/pure_rust_builder/build_pipeline.rs)
   uses `adze-glr-core` to compute FIRST and FOLLOW sets and construct the
   LR(1) table. `adze-tablegen` supplies the table compression and code
   generation. The build writes a Rust module containing the language data
   and the document entry point.
4. When rustc compiles the grammar, [`adze-macro`](../../macro/src/expansion.rs)
   expands `#[adze::grammar]`. It includes the generated file, defines
   `grammar::parse` and generates implementations of `Extract` that build
   the Rust values.

The pure-Rust path uses [Rust dependencies](../../runtime/Cargo.toml).
You can inspect the runtime and build tool that Cargo selected with
`cargo tree --locked -p downstream-demo --depth 1` from the checkout.

### During a parse

Both generated functions use the [runtime's engine selection](../../runtime/src/__private.rs).
The decision uses the decoded table and the compiled features.

- A table with no remaining conflicts uses deterministic LR parsing.
  Precedence can resolve conflicts during generation. With `glr` disabled,
  the runtime also selects LR for a conflicted table.
- With `glr` enabled, a remaining conflict and a streaming-capable generated
  lexer select the streaming GLR driver. A conflicted table with a generated
  lexer that cannot stream gets a capability error in that profile.
- If the selected engine fails, the runtime reports the failure. It does
  not retry the input with another engine.

The experimental [`adze-engine`](../../engine/README.md) stands beside these. The
functions of a parser that was built from a `grammar.js` or `grammar.json` select
it, because the build writes Tree-sitter's own tables for it. A grammar from Rust
types never runs on it.

The [engine reference](../reference/parser-engine-ownership.md) also covers
synthetic tables without a generated lexer. For an ambiguous grammar, see
[how to inspect the selected parse and its alternatives](../tutorials/glr-quickstart.md#ambiguity-walkthrough).

## Data flow from source to a value

Run the [example application](../../samples/downstream-demo/src/main.rs)
from the checkout root.

```sh
cargo run --locked -p downstream-demo --quiet -- --document "4 + 5 * 6"
```

```text
input: 4 + 5 * 6
syntax: complete
root: source_file (bytes 0..9)
diagnostics: 0
typed AST: Add(Number(4), (), Mul(Number(5), (), Number(6)))
```

The document owns the original text and the selected syntax tree. Its
root spans all nine bytes. Multiplication binds more tightly, so the right
operand of `Add` is a `Mul`. The application extracts that value with
`document.ast::<Expr>()`. Calling `grammar::parse` on the same string
would start a separate parse.

## Debugging and artifacts

The example declares `#[adze::grammar("downstream_arithmetic")]`. Its
generated Rust file is relative to the build script's `OUT_DIR`.

```text
grammar_downstream_arithmetic/parser_downstream_arithmetic.rs
```

To inspect the intermediate grammar and node types, run the following
from the checkout in a POSIX shell. In a fresh PowerShell session, run
`$env:ADZE_EMIT_ARTIFACTS = 'true'` and then the `cargo` part of this
command.

```sh
ADZE_EMIT_ARTIFACTS=true cargo build --locked -vv -p downstream-demo
```

Find the `OUT_DIR` for `downstream-demo` in the verbose Cargo output. If
Cargo reports `Fresh` and skips the script, repeat the build with
[fresh target and build directories](../how-to/upgrade-a-parser.md#1-save-a-working-baseline).
Look for `grammar.ir.json` and `NODE_TYPES.json` beside
the Rust file. Make changes in the annotated source because a later
build can replace the generated files.

## Next steps

- [Build your first parser](../tutorials/quickstart-10-minutes.md).
- [Choose between a value and a document](mental-model.md).
- [Handle syntax and conversion failures](../reference/usage-examples.md#error-handling).
- [Measure parsing separately from build time](../how-to/optimize-performance.md).
