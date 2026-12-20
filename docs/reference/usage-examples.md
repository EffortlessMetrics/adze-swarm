# Adze usage examples

Try the [arithmetic application](#simple-expression-parser), read
[a settings record](#custom-transformations) or [find cells by their text](#integration-examples).
Run the commands from the root of an Adze source checkout with Rust 1.95.0.
They use the local crates. To start a new project instead, follow
[Build your first parser](../tutorials/quickstart-10-minutes.md).

## Basic grammar definition

Open [`samples/downstream-demo/src/lib.rs`](../../samples/downstream-demo/src/lib.rs).
The language root is `Expr`. The number rule stores an `i32`, and the
operator rules each store two operands. The parser recognizes the digits
before it attempts the numeric conversion.

```rust
Number(#[adze::leaf(pattern = r"\d+", try_transform = |v| v.parse::<i32>())] i32),
```

That line is one variant of the sample enum. Keep the [manifest](../../samples/downstream-demo/Cargo.toml)
and [build script](../../samples/downstream-demo/build.rs) with the grammar.
To use the same setup in your own crate, see [installation](../tutorials/getting-started.md#installation).

## Simple expression parser

Run the application with no arguments to check precedence.

```sh
cargo run --locked -p downstream-demo --quiet
```

```text
input: 1 + 2 * 3
typed AST: Add(Number(1), (), Mul(Number(2), (), Number(3)))
```

The tree represents `1 + (2 * 3)`. To try another expression, pass one
quoted argument after `--`. The [application](../../samples/downstream-demo/src/main.rs)
calls `grammar::parse(source)` and handles `Result<Expr, Vec<ParseError>>`.

```sh
cargo run --locked -p downstream-demo --quiet -- "4 + 5 * 6"
```

## Error handling

Replace the expression with any input in the table. The sample exits with
code 1, writes diagnostics to standard error and prints no typed value.

| Input | Byte range | What went wrong |
| --- | --- | --- |
| `1 + @` | `4..5` | The parser expected a number. |
| `1 + 🍋` | `4..8` | The unexpected character takes four bytes in UTF-8. |
| `1 +` | `3..3` | The operand is missing at the end of the input. |
| `2 * 2147483648` | `4..14` | The token fits the grammar but exceeds `i32::MAX`. |

Report each error with `error.display_with_source(source)`. Use the
original string, including its line endings, for the caret and
`error.byte_span()`. These ranges exclude the end byte.

Run the [application tests](../../samples/downstream-demo/tests/demo_cli.rs)
to check exit codes, source excerpts, conversion failures and recovery.

```sh
cargo test --locked -p downstream-demo --test demo_cli
```

## Tree traversal

An editor can keep the syntax even when evaluation fails. Try the
application's `--document` option with an extra number.

```sh
cargo run --locked -p downstream-demo --quiet -- --document "1 + 2 3"
```

Expect `syntax: recovered` and an error at `6..7`. This command also exits
with code 1. See [the difference between recovery and conversion](../explanations/mental-model.md).

For a clean expression, call `grammar::parse_document(source)`, then inspect
`document.tree().root()`. A range from that tree can recover the exact text
with `document.source_slice(range)`. The following assertions come from
`document_source_slice_works` in the [sample tests](../../samples/downstream-demo/src/lib.rs).

```rust
let doc = grammar::parse_document("1 + 2").expect("should parse");
// "1" is bytes 0..1
assert_eq!(doc.source_slice(0..1), Some("1"));
// "+" is bytes 2..3
assert_eq!(doc.source_slice(2..3), Some("+"));
```

## Custom transformations

In the [settings example](../../examples/cookbook/examples/config.rs),
the application needs to tell a missing flag from an explicit `false`.
Run the built-in input and then supply a value.

```sh
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --example config
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --example config -- "{ host: web, port: 80, debug: false, tags: [a, b] }"
```

```text
host=api port=8080 debug=unset tags=[]
host=web port=80 debug=false tags=[a, b]
```

The [grammar](../../examples/cookbook/src/lib.rs) keeps the optional flag.
The application maps its three cases to `unset`, `false` and `true` when
preparing the output. Keep application defaults at that step so the caller
can still distinguish absence from an explicit value.

## Programming language parser

To add a declaration to a small language, start with the
[retry policy grammar](../../samples/config-dsl/README.md). It recognizes
a list of targets, comments and an optional timeout. Follow the
[edit exercise](../../samples/config-dsl/README.md#make-the-edits-yourself)
to add `backoff`, diagnose a missing Rust type and verify that the rebuilt
parser accepts the new syntax.

For larger examples, review the [language fixtures](language-support.md).
Their coverage varies by grammar and feature.

## JSON parser

For a grammar that accepts quoted keys and integer values, see the
[JSON-like object fixture](../../example/src/json_like.rs). It checks
`{ "name": 42 }` and rejects an entry missing its colon. It covers a
limited object syntax. Use a dedicated JSON implementation if you need
the entire JSON language.

If you need to **output** syntax as JSON, enable `serialization` and
follow the [document JSON recipe](parser-cookbook.md#document-json-projection).
Check the schema version before consuming the result.

## Integration examples

To highlight whole cells named `blue` in `blue, green, blue`, run
the [document query example](../../examples/cookbook/examples/query.rs).

```sh
cargo run --locked --quiet --manifest-path examples/cookbook/Cargo.toml --features query --example query
```

```text
0..4 blue
13..17 blue
2 matches
```

The query compares each captured cell's text to `blue`. Append
`-- "blueberry, red"` to check that a prefix alone produces `0 matches`.
See [query patterns and ranges](../how-to/query-with-metadata.md)
or the [Tree-sitter adapter](tree-sitter-compatibility.md) for the
supported editor operations.

## Grammar analysis

If you expected a different tree, check the [precedence rules](../how-to/handle-precedence.md)
first. For an ambiguous grammar, inspect the
[alternatives reported by the parser](../tutorials/glr-quickstart.md#ambiguity-walkthrough).
[Build artifacts](../explanations/architecture.md#debugging-and-artifacts)
show the lowered grammar and generated node types.

## Performance optimization

Check that the same inputs still produce the same values and error ranges
after an edit. Then [measure the operation you changed](../how-to/optimize-performance.md).
For more examples, run `just cookbook` or select one of the
[individual cookbook tests](parser-cookbook.md#proof).

## Best practices

When you add a grammar rule, keep three small regression cases alongside
it. Check the exact Rust value for a valid input, the error range for a
missing operand and the result when a token matches but conversion fails.
The [arithmetic tests](../../samples/downstream-demo/src/lib.rs) show how
to check a range on both the typed and document paths.

<details>
<summary>Earlier examples</summary>

The [previous guide](https://github.com/EffortlessMetrics/adze-swarm/blob/d63e0ee6fb3b64f14867e86b0cf01a28dd4bbdd3/docs/reference/usage-examples.md)
contains historical sketches for a calculator, a C-like language, an
interpreter and an editor. They predate these instructions and include
incompatible error types. Use the linked source examples above with this
checkout.

</details>
