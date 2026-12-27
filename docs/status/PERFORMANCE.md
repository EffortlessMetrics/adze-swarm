# Performance Guide

Start with the operation your users wait for. A grammar rebuild, a typed
parse and a query on an existing document have different costs. Use the
same input and check the result before comparing times.

| Question | Where to start |
| --- | --- |
| How long does the generated parser take? | [Run the generated arithmetic fixtures](../how-to/optimize-performance.md#benchmarking). |
| What do extraction and projection cost? | [Compare the four parser operations](../how-to/optimize-performance.md#benchmarking) and the [bounded extraction experiment](#cost-of-bounded-typed-extraction). |
| How long does a grammar edit take to rebuild? | [Measure a grammar edit](../how-to/optimize-performance.md#measure-a-grammar-edit). |
| Does a runtime benchmark still exercise a valid input? | [Run the runtime smoke check](#running-benchmarks). |
| Can I compare two product runs? | [Record the runner, fixtures and results twice](../perf/baselines.md#measure-twice). |

## Running Benchmarks

From the workspace root, start with the short check. It builds the optimized
benchmarks and exercises each [Criterion](https://bheisler.github.io/criterion.rs/book/)
case once. The first build can take several minutes.

```bash
./scripts/run-benchmarks.sh --test
```

Expect 59 named successes across nine runtime targets. The script requires
every case to run exactly once in the correct target. It rejects a missing,
renamed or duplicate case even when the total stays the same. This run
checks correctness and coverage only.

Use `--no-run` to compile the targets, or run the script without arguments
to collect timing distributions for the runtime. For one target, use Cargo
directly. These examples run the same edit workloads in two modes.

```bash
# One iteration per case with fixture checks
cargo bench --locked -p adze --features unstable-benches --bench incremental_simple -- --test

# Warmup, sampling and analysis
cargo bench --locked -p adze --features unstable-benches --bench incremental_simple
```

The `adze` package has four default benchmarks. Five more require
`unstable-benches`. Keep the default `pure-rust` feature for the v4 and
incremental cases. The runtime fixtures build their own grammars from IR
and use the same dependencies as the packaged targets.

### Benchmark inventory and credibility

| Runtime target | Cases | What the timed operation includes |
| --- | ---: | --- |
| `simple_bench` | 7 | Lexer setup and tokenization of expressions, program fragments and long tokens. |
| `glr_parser_bench` | 5 | Lexing and fixed-token GLR parsing through the selected tree. |
| `pure_rust_bench` | 2 | Building an owned parse tree or a document using the v4 adapter. |
| `runtime_parse_serialize_bench` | 7 | Parsing three sizes, two fixture-specific encoders, node counting and tree construction. |
| `parser_benchmark` | 4 | Lexing and parsing arithmetic with explicit precedence levels, including nesting and a 100-term sum. |
| `parser_bench` | 5 | Lexer setup and recovery, then separate parses of tokens prepared before timing. |
| `incremental_simple` | 9 | Initial parses, same-width substitutions and deletions in contiguous letters. |
| `incremental_parsing` | 11 | Initial parses and deletions from spaced letters, including edits at both ends. |
| `incremental_benchmark` | 9 | Initial parses and replacing one number with a wider number at different positions in a sum. |

These are adapter and component measurements. See the
[generated parser inventory](../../benchmarks/README.md#inventory) for
`adze-benchmarks` and [performance baselines](../perf/baselines.md)
for the product workloads. `cargo xtask bench` selects
`glr_performance_real`. The explicit `--workspace` mode of
`scripts/run-benchmarks.sh` runs Cargo's workspace benchmarks with default
features, including build and infrastructure workloads.

A parser can branch during parsing and still return one tree. The GLR
fixture checks five distinct complete alternatives for `1 + 2 + 3 + 4`.
For the six-term mixed expression and the eight-term sum, it verifies the
operators and term counts, a peak of at least five active stacks and one
or more complete parses. The parser may compress stacks. These checks
allow a single result and make no claim about exhaustive enumeration.

### Incremental parsing (Experimental)

Each timed edit starts with its own parser and old forest. The harness
tokenizes the updated source before measurement, passes the actual edit to
`parse_incremental` and checks the result against a fresh parse and the
terminal stream. For example, deleting the middle letter of `a a a` leaves
two spaces. The last letter now starts at byte 3.

In `incremental_simple`, `replace_reuse` changes a letter without changing
the token kinds or their byte spans. The fixed-token adapter can reuse the
immutable forest. `delete` moves the later tokens, so the adapter resumes
from its state before the edit and parses the rest. Deleting the first token
takes a full parse. The fixtures check `last_parse_status()` before timing either path.
Include the cost of lexing and editor updates separately when evaluating an
application. The [document lifecycle](../how-to/incremental-parsing.md)
remains experimental.

These targets do not time `pure_incremental::IncrementalParser`. It has no
recorded baseline. What it saves depends on where the edit is, because the
tree stores absolute positions and every node after the edit must be updated.

### Interpreting results

Criterion normally writes reports below `target/criterion`. A custom Cargo
target directory changes the output location. Compare the same target and
case under matching compiler, profile, features, hardware and input. The
reported interval estimates uncertainty. A large p-value alone cannot show
that two versions are equivalent.

When adding a runtime case, use a distinct name, check the parsed value or
terminal stream and fail on unexpected recovery. Register a new target with
`harness = false` in [the runtime manifest](../../runtime/Cargo.toml). Update
the expected names in [the smoke check](../../scripts/run-benchmarks.sh)
and the counts in the table above together. Run the smoke check before
recording timings.

## Cost of bounded typed extraction

For a deeply nested expression, the parser can finish before it is safe to
build a recursive Rust value. Generated extraction uses an explicit stack
and checks the [typed depth limit](../adr/ADZE-ADR-0010-extraction-depth-safety.md).
Syntax-only wrappers and flat list elements do not consume that budget.

Run the [advisory example](../../benchmarks/examples/typed_extraction.rs)
to compare extraction from a parsed node, projection from a document and
the complete typed parse. It checks the values before timing. Each iteration
includes dropping the result.

```sh
cargo run --locked --release -p adze-benchmarks --example typed_extraction
```

The table shows before → after in **µs per operation** on December 15, 2026.
The expression is `1` in the indicated number of parentheses. The list
contains the numbers 0 through 127 separated by a comma and a space.

| Fixture | Direct extraction | Document AST | Typed parse |
| --- | ---: | ---: | ---: |
| Depth 0 | 0.223 → 0.165 | 0.449 → 0.414 | 41.515 → 39.763 |
| Depth 16 | 3.584 → 3.821 | 8.435 → 8.803 | 58.673 → 59.463 |
| Depth 128 | 28.778 → 37.994 | 63.237 → 65.359 | 162.260 → 168.449 |
| Flat list | — | 55.560 → 54.844 | 1,742.436 → 1,762.308 |

These are medians of 17 interleaved pairs, reversing order each time.
The isolated driver used the same fixtures, loop counts and 100 warmups
as the example. It linked `adze` with `pure-rust,glr` and `adze-example`
from `6199bfc1` and the extraction sources in `546684cd`, built with
Rust 1.100.1 at optimization level 3. The driver read scheduled thread
time from Linux procfs on one pinned x86-64 CPU. The example reports
wall time if scheduled time is unavailable. Compare like clocks.

At depth 128 the explicit stack cost about 9 µs in direct extraction
and the complete typed parse took about 4% longer. The machine was
shared and a separate nine-pair run showed smaller differences. Treat
these results as a local tradeoff estimate. Fixed-runner release
measurements have their own candidate, compiler and receipt requirements.
