# API Reference

Use the module that carries `#[adze::grammar]`. Here it is `grammar`,
and `Expr` is the type marked `#[adze::language]`. The names refer to
the [arithmetic application](https://github.com/EffortlessMetrics/adze-swarm/tree/main/samples/downstream-demo).
The [support tiers](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/status/SUPPORT_TIERS.md) describe
which operations are covered for each feature.

## Generated `parse()`

Call `grammar::parse(source)` when you need a Rust value. For this
grammar the result is `Result<Expr, Vec<ParseError>>`. On error, keep
the original source and format each problem with
`error.display_with_source(source)`. The [application code](https://github.com/EffortlessMetrics/adze-swarm/blob/main/samples/downstream-demo/src/main.rs)
shows how to send these messages to standard error.

## Generated `parse_document()`

Use `grammar::parse_document(source)` to retain syntax and locations.
The result is `Result<AdzeDocument, Vec<ParseError>>`. An error means
the parser could not construct a document. If it returns a document,
check `document.outcome()`.

| Outcome | What the caller can do |
| --- | --- |
| `Complete` | Read the tree and try extracting a value. Conversion can still fail. |
| `Recovered` | Inspect the usable syntax and show diagnostics. |
| `Failed` | Show diagnostics. The tree lacks trustworthy named syntax. |

The [document API](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/src/document.rs) includes the following
operations.

| Operation | What you get |
| --- | --- |
| `document.tree().root()` | The selected syntax root |
| `document.source_text()` | The source snapshot |
| `document.source_slice(range)` | A UTF-8 slice, or `None` if the byte range is invalid |
| `document.diagnostics()` | Syntax diagnostics for this snapshot |
| `document.ambiguities()` | Retained ambiguity summaries |
| `document.ast::<Expr>()` | A typed result or conversion and extraction errors |
| `document.to_json_value()` | The experimental document JSON value with `serialization` enabled |

To see why the distinction matters, try
[an overflow and a recovered expression](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/explanations/mental-model.md)
or read [Error Recovery](../guide/error-recovery.md).

## Grammar attributes

| Attribute | Role |
| --- | --- |
| `#[adze::grammar("name")]` | Declare a grammar module. |
| `#[adze::language]` | Mark the root type. |
| `#[adze::leaf(pattern = "...")]` | Match a regular expression. |
| `#[adze::leaf(text = "...")]` | Match a literal. |
| `transform` in a leaf | Convert a matched value directly. |
| `try_transform` in a leaf | Return a `Result` when conversion can fail. |
| `#[adze::extra]` | Declare whitespace or comments the grammar can skip. |
| `#[adze::prec_left(1)]` and `#[adze::prec_right(1)]` | Give a rule a precedence level and associativity. |
| `#[adze::prec_dynamic(1)]` | Score a rule for choosing between complete GLR readings. |

See [grammar definition](../guide/grammar-definition.md) for examples.

## Runtime traits

The macro implements `Extract` for grammar types. It constructs your
structs and enums from the selected parse. `Option<T>` represents an
optional part, `Vec<T>` holds repeated elements and `Box<T>` permits
recursive definitions. See [grammar patterns](../guide/grammar_patterns.md)
for examples of the supported shapes.

## Feature flags

These features belong to the [`adze` dependency](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/Cargo.toml).
The [installation guide](../getting-started/installation.md) shows the
local feature that also tells the build script to use the pure-Rust path.

| Feature | Use |
| --- | --- |
| `pure-rust` | Default backend. Typed parsing is Stable for supported grammars. |
| `glr` | Stabilizing conflict routing for supported ambiguous grammars |
| `serialization` | Core table serialization and the experimental document JSON projection |
| `ts-compat` | Stabilizing selected-tree adapter |
| `query` | Stabilizing query subset |
| `incremental_glr` | Experimental incremental work |
| `wasm` | Advisory build checks |

## Compatibility and tooling

- [Query and pattern matching](../guide/query-patterns.md) covers text predicates and byte ranges.
- [GLR parsing](../advanced/glr-parsing.md) explains the difference between alternatives and the selected tree.
- [CLI reference](cli-reference.md) covers project commands and output formats.
- [Known limitations](known-limitations.md) describes what to check for a new integration.
