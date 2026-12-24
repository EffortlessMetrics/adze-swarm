# Performance Optimization

Are you waiting for a parser to build, a program to start or an expression
to parse? Measure those operations separately. A faster parse may have
little effect on a command that starts a new process for every file.

## Time the parser

From the root of the checkout, preview the arithmetic benchmark with the
pinned toolchain.

```sh
cargo run --locked -q -p xtask -- perf-receipt --profile product-smoke
```

This prints a plan. For measurements, follow the
[two-run example](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/perf/baselines.md#measure-twice).
It writes two JSON files in a new directory. Keep both and check that
the fixture results passed before you compare timings.

Pick a fixture size and find the following rows in `cases`.

| If your application needs | Look at |
| --- | --- |
| A Rust value from text | `parse` |
| Syntax and diagnostics from text | `parse_document` |
| A Rust value from an existing document | `typed_ast_projection` |
| JSON from an existing document | `json_projection` |

For example, an editor with a document can try `document.ast::<Expr>()`
using its grammar's root type. Verify that this yields the expected value
and handles [conversion errors](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/explanations/mental-model.md).
Both projection measurements start with a document already in memory.

The `cli_starter` case records the first launch of `adze --version` and
the median of three more launches. A first launch can use cached files.
A measurement on your workstation is useful for local comparisons.

## Time a grammar edit

The [starter exercise](https://github.com/EffortlessMetrics/adze-swarm/blob/main/scripts/fixtures/package-starter/README.md#measure-the-starter-edit-loop)
records the first build, a rebuild without a change and a rebuild after
adding subtraction. It also checks that the edited parser handles the new
operator. Compare each step with the same step on the next run.

## Check your own workload

Collect examples of valid input, errors and any intentional ambiguity.
Keep input bytes, toolchain, features and hardware fixed across runs.
Measure memory separately. See
[Measure parser performance](https://github.com/EffortlessMetrics/adze-swarm/blob/main/docs/how-to/optimize-performance.md)
for the measurement boundaries and profiling workflow.
