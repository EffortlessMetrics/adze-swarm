# Architecture Overview

Use this map when a grammar builds but the result is wrong. Keep the
smallest reproducing input and a record of the feature set. The
[application walkthrough](../guide/architecture.md) explains what a
caller should see, and the [crate map](../architecture.md) shows the
packages involved.

## Trace a build

1. **Find the inputs.** In the [build entry point](https://github.com/EffortlessMetrics/adze-swarm/blob/main/tool/src/build_parsers/mod.rs),
   `build_parsers` reads the local feature and environment. The
   [pure-Rust builder](https://github.com/EffortlessMetrics/adze-swarm/blob/main/tool/src/build_parsers/pure_rust.rs)
   calls `build_parser_for_crate_with_inputs`. Check `emit_input_watches`
   if a file edit fails to trigger a rebuild.
2. **Inspect the grammar.** In the [generation pipeline](https://github.com/EffortlessMetrics/adze-swarm/blob/main/tool/src/pure_rust_builder/build_pipeline.rs),
   `prepare_grammar` prepares the symbol registry, desugars pattern
   wrappers and validates field origins before computing FIRST and
   FOLLOW sets. Check [the emitted IR](../guide/parser-generation.md#generated-artifacts)
   for the rule you expect.
3. **Follow the table.** `build_parse_table` constructs the LR(1)
   automaton and normalizes table indexing. Inspect
   [conflict reports](../advanced/visualization.md) if a state has
   unexpected actions. For a discrepancy after code generation,
   compare the decoded table with the table before emission.
4. **Find the entry points.** The generation pipeline emits
   `parse_document` and `START_IDENTITY`. The [macro expansion](https://github.com/EffortlessMetrics/adze-swarm/blob/main/macro/src/expansion.rs)
   includes that module and generates `parse` and implementations of
   `Extract`. A missing generated file can indicate a mismatch between
   the grammar name, build root or feature configuration.

## Trace a parse

Both entry points use the [runtime dispatch policy](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/src/__private.rs).
Use `engine_dispatch_for_table` to follow the choice for the decoded
table. The generated `HAS_CONFLICTS` hint alone cannot tell you the
route. The [engine ownership guide](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/reference/parser-engine-ownership.md)
lists the supported combinations.

For a runtime failure, separate the following observations.

| Observation | Next check |
| --- | --- |
| The parser rejects input before constructing a document. | Keep the errors and render them against the original input. Verify the lexer matched the intended token. |
| A returned document reports diagnostics. | Check `outcome()`, the selected syntax and the location of each diagnostic. |
| The document is complete but the typed result fails. | Inspect `ast::<Root>()` and conversions in the grammar. Check the token range in each error. |
| The typed result succeeds but a capture has the wrong text. | Confirm that the byte range and source came from the same document. Check the [query fixture](../guide/query-patterns.md). |

The [document implementation](https://github.com/EffortlessMetrics/adze-swarm/blob/main/runtime/src/document.rs) defines
the outcomes, range access, metadata and typed projection. Preserve
the error or value seen through the public API in a regression test.

## Test at the boundary that failed

Run commands from the checkout root. Start with the closest test.

| Failure | Check |
| --- | --- |
| Application values, syntax outcomes or command exit status | `cargo test --locked -p downstream-demo --test demo_cli` |
| Conflict detection and ambiguity analysis | `cargo test --locked -p adze-glr-core --test conflict_detection_comprehensive --test ambiguity_detection_comprehensive` |
| Generated conflict routing or selected-tree behavior | `cargo test --locked -p adze --features pure-rust,glr --test glr_conflict_matrix` |
| Scanner token validity | `cargo test --locked -p adze --test external_scanner_valid_symbols_dispatch_test` |
| Recipes and their printed results | `just cookbook` |

Check the target name and the number of executed tests in the output.
For example, `glr_conflict_matrix` can run **zero tests** without
`glr`. Even a successful Cargo exit cannot establish conflict behavior
in that case.

Use [golden tests](golden-tests.md) to compare a specific grammar and
input with a reference tree. Before updating an expectation, establish
the intended behavior independently and explain why the previous
expectation changed. Keep the original failure for comparison.

For changes to the seven core crates, run `just ci-supported`.
Use [Contributing](contributing.md) and [Testing](testing.md) to choose
any additional platform or feature checks.

## Performance

Measure a representative workload with the [performance guide](../guide/performance.md).
If an experiment changes the IR, check the
[optimizer tests](../advanced/optimizer-usage.md) and compare values
and diagnostics before timing it. Use fresh output directories for
comparisons across revisions.

<details>
<summary>Earlier design notes</summary>

The [previous chapter](https://github.com/EffortlessMetrics/adze-swarm/blob/d63e0ee6fb3b64f14867e86b0cf01a28dd4bbdd3/book/src/development/architecture.md) preserves
historical diagrams, experiments and proposed extensions. It includes
obsolete API examples and hypothetical metrics. Use the linked source
and tests above for the current checkout.

</details>
