# GLR Parsing

Consider `1 + 2 + 3`. Should it mean `(1 + 2) + 3` or `1 + (2 + 3)`?
Both evaluate to six, so checking the number alone can hide a grouping
bug. Inspect the shape of the result.

If your language defines the answer, express that with
[precedence and associativity](../guide/glr-precedence-resolution.md).
When the grammar permits more than one reading, Generalized LR (GLR)
parsing can follow competing actions.

## How to see the alternatives

From the checkout root, run the
[ambiguous expression example](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/examples/glr_ambiguity.rs).

```sh
cargo run --locked --quiet -p adze --features pure-rust,glr --example glr_ambiguity
```

The first example prints the selected value and a summary. Look for
these two lines.

```text
selected typed AST: Binary(Number(1), "+", Binary(Number(2), "+", Number(3)))
ambiguity summary: span=0..9 alternatives=2 selected=Some(0) reason=StableStructuralTieBreak
```

The nested expression is on the right. The example's grammar intentionally
leaves a conflict. Use the grouping rule of your own language when it
matters which tree the parser picks. When only the complete input shows
which reading is right, score the one you prefer with
[`#[adze::prec_dynamic(1)]`](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/how-to/handle-precedence.md#prefer-one-reading-of-ambiguous-input).

## Selected tree and ambiguity summary

The example obtains a typed value with `grammar::parse(source)` and
separately asks for a document with `grammar::parse_document(source)`.
It checks that `document.ast::<Expr>()` agrees with the typed result.

On a document, `document.tree().root()` gives the selected root.
Inspect `document.ambiguities()` to see retained alternatives and their
source ranges. The [Tree-sitter adapter](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/tree-sitter-compatibility.md)
exposes the selected tree. A summary describes the choices without
exporting every node on every branch.

## When the runtime uses GLR

The [runtime](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/src/__private.rs) checks the decoded table
and the enabled features. A conflict-free table uses deterministic LR.
Disabling `glr` also selects LR. For a conflicted table with `glr` enabled,
a streaming-capable generated lexer selects streaming GLR. A generated
lexer without that capability produces an unsupported-table error for
that combination. The runtime reports a failure on the selected engine
without retrying the parse on another engine.

See [engine selection](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/parser-engine-ownership.md)
for the separate handling of tables without a generated lexer.

## Diagnostics and errors

The same example shows two ways a typed result can fail.

- `2 * 2147483648 + 3` has complete syntax. The integer cannot fit into
  `i32`. Conversion reports bytes `4..14`.
- In `1 + @` the unexpected token occupies bytes `4..5`. The document
  carries a syntax diagnostic. This input yields no ambiguity summaries.

Always handle the error return from `parse_document` as well as
[diagnostics on a returned document](../guide/error-recovery.md).

## Testing GLR behavior

The [conflict matrix](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/tests/glr_conflict_matrix.rs)
requires both `pure-rust` and `glr`. The second command exercises
the lower-level conflict and ambiguity cases in separate test targets.

```sh
cargo test --locked -p adze --features pure-rust,glr --test glr_conflict_matrix
cargo test --locked -p adze-glr-core --test conflict_detection_comprehensive --test ambiguity_detection_comprehensive
```

Check that each target ran tests. For your own grammar, assert the
selected value, the relevant source ranges and the alternatives you
expect. Include malformed input.

## Performance and support

The cost of GLR depends on the number of competing paths and how long
they stay active. [Measure](../guide/performance.md) the inputs that
actually cause your conflicts. GLR routing is Stabilizing for documented
conflict classes. See [known limitations](../reference/known-limitations.md)
and [visualization tools](visualization.md).
