# Measure parser performance

Start with the operation your users wait for. Generating a parser during a
build, starting a CLI process and parsing with an already running program
have different costs. Pick a repeatable input and decide what result must
stay the same before timing a change.

| Question | Where to start |
| --- | --- |
| How much time goes into parsing, extracting a value or producing JSON? | [Run the arithmetic measurements](#benchmarking). |
| How long does a grammar edit take to rebuild? | [Measure the installed starter](#measure-a-grammar-edit). |
| How much memory does my application retain? | [Profile a representative workload](#memory-usage). |
| Does a release candidate meet its target? | Use the [candidate measurement plan](../release/candidate-receipt-plan-0.10.0.md) on the selected fixed machine. |

## Benchmarking

From the checkout root, use the pinned Rust 1.95.0 toolchain. Preview the
operations and fixtures first.

```sh
cargo run --locked -q -p xtask -- perf-receipt --profile product-smoke
```

This prints a plan. The angle brackets in that output mark values to
replace. Use the [two-run example](../perf/baselines.md#measure-twice)
for complete Bash commands that write results to separate files.

With `--run` the [harness](../../xtask/src/perf_receipt.rs) checks the
fixture values and times three sizes of arithmetic input in release mode.
For each size, compare the same operation across runs.

| Result in `cases` | What the timer covers |
| --- | --- |
| `parse` | Parsing into a typed value |
| `parse_document` | Building a syntax document |
| `typed_ast_projection` | Extracting a typed value from a document prepared before timing |
| `json_projection` | Producing the JSON value from a prepared document |

If an application already has the document, try `document.ast::<Expr>()`
with its root type in place of `Expr`. Compare the value, diagnostic ranges
and failure cases with the previous implementation. If the application
only needs a value, start with `grammar::parse`.

The CLI case times `adze --version`. It records the first launch after
the build and the median of the next three launches. Even the first
launch can benefit from the OS file cache. In the `cli_starter` case,
`cargo_fresh` says whether Cargo reused a binary and `cli_sha256`
identifies that binary.

## Measure a grammar edit

Follow [Measure the starter edit loop](../../scripts/fixtures/package-starter/README.md#measure-the-starter-edit-loop)
to time an installed starter. Save the first build in an empty target
directory, the rebuild with no changes and the rebuild after one grammar
edit separately. Check that the edited parser accepts the new syntax and
still rejects bad input. Reusing stale generated code can make a build
look faster.

The repeated-parse samples use the edited grammar in one process. Compare
them separately from Cargo wall time. See the
[trial and reporting instructions](../perf/baselines.md#installed-starter-build-and-edit-costs-1128)
for the number of runs, build settings and exclusions.

## Runtime modes

The pure-Rust runtime supports deterministic LR parsing and, with `glr`,
a streaming GLR path for supported conflicted tables. The
[engine decision](../explanations/architecture.md#during-a-parse) depends
on the actual table and available capabilities. Run a separate workload
for ambiguity. The arithmetic measurements above cannot predict the cost
of retaining alternatives in your grammar.

## Profiling

The `ADZE_LOG_PERFORMANCE` switch belongs to the
[experimental builder](../../runtime2/src/builder.rs) in
[`runtime2`](../../runtime2/Cargo.toml). Setting it on an application
that uses the published `adze` runtime won't produce these measurements.

Profile the same release binary and inputs you measured. If a profile
points to the grammar, change one rule at a time and check the
[expected tree](handle-precedence.md). Resolving ambiguity by changing
precedence can change the expression your application evaluates.

Keep the source revision, features, target, toolchain, input bytes and
machine details with the results. Repeat the unchanged build first to
estimate natural variation. An advisory comparison on a developer machine
can guide investigation. It cannot establish a release threshold.

## Memory usage

A document keeps its source text and syntax data alive. Track the number
and size of documents your program retains. Measure peak memory and
allocations separately with a profiler appropriate for the application.
The timing files omit those measurements.

For an editor, inspect the [incremental parsing status](incremental-parsing.md)
after each edit. Include full reparses when reporting the cost of the
editing session. Record which edits fell back to a full parse.
