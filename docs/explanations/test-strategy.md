# How Adze is tested

A test in Adze has to show that something a user relies on works. The number
of tests isn't the goal. A feature is Stable only when its claim, the command
that proves it, the CI job, the examples and the known limits agree. The
[support tiers](../status/SUPPORT_TIERS.md) record that for each feature.

## Test each layer for what it owns

A grammar passes through several crates before it becomes a parser. Test a
bug in the first layer that gets it wrong. A failure there is small and easy
to read.

| Layer | What its tests should show |
| --- | --- |
| `adze-ir` | A grammar is validated, and helper rules keep its meaning. |
| `adze-glr-core` | FIRST and FOLLOW sets, states and actions are correct, and real conflicts are kept. |
| `adze-tablegen` | A compressed table gives the same actions as the original. |
| `adze-tool` | Rust types become the intended grammar, and a bad grammar gives a clear error. |
| `adze` | Input becomes the right typed value, document or diagnostic. |
| CLI and examples | A new project builds and runs the way the documentation says. |

A user-visible change also needs a test at the end of the chain. A correct
table is no help if the generated code reads it wrongly.

## Choose the kind of test

**Example tests** check one input and its exact result. Start here. Compare
the whole value or the error's position. `is_ok()` alone passes when a parser
stops early or builds the wrong tree.

**Property tests** use `proptest` to check a rule over many generated inputs.
They suit round trips, such as compressing and reading a table, and
comparisons between two implementations.

**Snapshots** use `insta` for generated code and long output. Review a changed
snapshot against what you expect, because accepting it makes the new output
the expected one.

**Reference comparisons** in [`golden-tests/`](../../golden-tests/README.md)
check recorded data and selected Tree-sitter behavior. They cover the parts
listed there and don't show general Tree-sitter parity.

**Fuzz targets** in [`fuzz/`](../../fuzz/fuzz_targets) and
[`runtime/fuzz/`](../../runtime/fuzz) search for crashes and hangs. A scheduled job also replays and mutates inputs through generated
parsers. A clean run covers only the inputs it tried.

**Clean project tests** create a new crate and build it as a user would. They
catch missing features and dependencies that the workspace hides. Samples in
several guides are built this way by
[`guide_samples.rs`](../../xtask/tests/guide_samples.rs).

**Benchmarks** measure time and don't decide correctness. See
[how to benchmark a parser change](../guides/PERFORMANCE_BENCHMARKING.md).

## Make a passing test mean something

- See the test fail for the right reason before you fix the bug.
- Check that the command ran the test. A misspelled filter runs zero tests
  and still exits successfully.
- Test with the features a user would enable. `--all-features` can hide a
  problem in a smaller set.
- Include input that should fail, and check what the error says and where.
- For an ambiguous grammar, check the selected tree and that repeated parses
  select it again.

## Know what isn't covered

These remain goals, not guarantees:

- checking every grammar and backend against Tree-sitter
- parsing large real-world projects for each bundled language
- failing CI when a parser becomes slower
- long fuzzing runs on every change

[Known failures](../status/KNOWN_RED.md) lists excluded and failing areas.
[AGENTS.md](../../AGENTS.md#proof-and-landing) says which checks a change
needs, and the [CI inventory](../ci/inventory.md) says where they run.
