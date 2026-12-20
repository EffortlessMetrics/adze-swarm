# Grammar Optimizer Usage Guide

For a slow build or application, first
[measure the operation](../guide/performance.md) you want to improve.
For a confusing parse, look at [operator grouping](../guide/glr-precedence-resolution.md)
and inspect the [generated grammar](../guide/parser-generation.md#generated-artifacts).
The optimizer described here is a tool for contributors working directly
with the grammar's intermediate representation (IR).

## What the feature enables

The [build tool manifest](https://github.com/EffortlessMetrics/adze-swarm/blob/main/tool/Cargo.toml) forwards the `optimize`
feature to `adze-ir/optimize`. The feature alone gives you no guarantee
that generation will transform a grammar or that a parser will run faster.

For example, the [grammar.js builder](https://github.com/EffortlessMetrics/adze-swarm/blob/main/tool/src/pure_rust_builder.rs)
deliberately skips a pass that could discard the start rule. Consider
`source → item` and `item → TOKEN`. A transformation that simply removes
both rules leaves a token with no way to parse it from `source`.

## Inspect a transformation

Start with the [IR tests](https://github.com/EffortlessMetrics/adze-swarm/blob/main/ir/tests/optimizer_api_tests.rs).
In `test_optimizer_new_and_optimize_basic`, look at the grammar before
the call to `optimizer.optimize(&mut grammar)`. Look at the grammar
again after the call. `OptimizationStats` counts transformations. A
larger count tells you nothing about how much work the parser saved.

```sh
cargo test --locked -p adze-ir --test optimizer_api_tests --test test_optimizer_safety
```

The [optimizer implementation](https://github.com/EffortlessMetrics/adze-swarm/blob/main/ir/src/optimizer.rs) takes a mutable
grammar. Keep an unchanged copy for comparison. In particular, check the
entry rule, token identities, field names and precedence. The separate
[`Grammar::optimize` method](https://github.com/EffortlessMetrics/adze-swarm/blob/main/ir/src/lib.rs) currently refreshes
production IDs. Use `GrammarOptimizer::optimize` to inspect the passes.

## Check the feature separately

Run the [feature test](https://github.com/EffortlessMetrics/adze-swarm/blob/main/tool/tests/test_optimizer_feature.rs) from
the checkout root.

```sh
cargo test --locked -p adze-tool --features optimize --test test_optimizer_feature
```

Confirm that `tests::test_optimizer_feature_enabled` runs. It calls the
optimizer on an empty grammar and checks for zero changes. The default
feature set only runs the compilation test in that target.

## Check the parser you ship

Run the same valid and invalid inputs through both versions. Compare
typed values, error spans, syntax fields and any ambiguity summaries.
If the results agree, compare build time, table size and parse time
separately. Keep the grammar, inputs and feature choices with the results.
