# Benchmark a parser change

Use this guide to measure generated-parser speed before and after a change,
and to find where the time goes. To choose what to measure, start with the
[performance guide](../status/PERFORMANCE.md).

Adze makes no blocking speed claim. No CI job compares times, so a slower
parser doesn't fail a pull request. The
[baseline policy](../perf/baselines.md) says what counts as evidence.

## Compare before and after

Run both measurements on the same quiet machine.

```bash
# On the code before your change
cargo xtask bench --save-baseline --baseline-name before

# On the code after your change
cargo xtask bench
cargo xtask compare-baseline before --threshold 5
```

`cargo xtask bench` runs the `glr_performance_real` benchmark. It checks that
each fixture parses before it times it. `--save-baseline` is a switch, and
`--baseline-name` gives the name. Without a name, the version in `Cargo.toml`
is used.

`compare-baseline` fails when a benchmark is slower than the threshold, in
percent. Read the report as well as the exit code:

- It reads only the latest `cargo xtask bench`. A plain `cargo bench` doesn't
  update those results.
- It fails when a saved benchmark has no current result, and lists each one.
- The committed `v0.8.0` baselines use benchmark names that no longer exist.
  Don't compare against them. Save your own first.
- Times from another machine aren't comparable.

Results are saved in `baselines/<name>.json`. Don't commit a local one.

For a small difference, use Criterion's own report. It runs a statistical
test between two consecutive runs:

```bash
cargo bench --locked -p adze-benchmarks --bench glr_performance_real
```

For a record that also covers documents, typed values and JSON, use the
[measured receipt](../perf/baselines.md#measure-twice).

## The fixtures

The arithmetic fixtures are one expression each, such as `1 - 2 * 3 - 4 * 5`.

| Fixture | Operators | Bytes |
| --- | ---: | ---: |
| `small` | 50 | 244 |
| `medium` | 200 | 1,096 |
| `large` | 500 | 2,896 |

```bash
cargo xtask fixtures-info
cargo xtask validate-fixtures
cargo xtask generate-fixtures --force
```

`fixtures-info` prints the sizes. `validate-fixtures` parses each file.
`generate-fixtures` writes missing files, and `--force` replaces the existing
ones.

This grammar resolves its operators with precedence. Its times say little
about a grammar with other rules or real ambiguity.

## Find where the time goes

```bash
cargo xtask profile cpu arithmetic large
cargo xtask profile memory arithmetic medium
```

| Profile | Tool | Output in `target/profile/` |
| --- | --- | --- |
| CPU | `cargo flamegraph`, installed if missing | `flamegraph_arithmetic_large.svg` |
| Memory | `heaptrack` | `heaptrack_arithmetic_medium.zst` or `.gz` |
| Memory, without `heaptrack` | Valgrind | `massif_arithmetic_medium.out` |

Add `--json` to save the command and output path next to the profile. It
doesn't contain measurements.

In a flame graph, width is time. Start with the widest function that belongs
to Adze.

## Add a benchmark

1. Add an input to `benchmarks/fixtures/`. If it is generated, extend
   [`xtask/src/fixtures.rs`](../../xtask/src/fixtures.rs).
2. Add the benchmark in `benchmarks/benches/` and register it in
   [`benchmarks/Cargo.toml`](../../benchmarks/Cargo.toml), including its
   entry in the classification table.
3. Check the parsed value before the timed loop. An input that fails to parse
   can look fast.
4. Add it to the [inventory](../../benchmarks/README.md).

Run each case once to check it without timing:

```bash
cargo bench --locked -p adze-benchmarks --bench glr_performance_real -- --test
```

## Troubleshoot results

| Observation | What to check |
| --- | --- |
| A large input is as fast as a small one | The parse may stop early. Compare the result to the whole input. |
| Times change between runs | Close other programs, keep the machine cool and compare Criterion's intervals. |
| `validate-fixtures` fails | A grammar change made the input invalid. Fix the grammar or generate the fixtures again. |
| `compare-baseline` lists saved benchmarks with no result | The latest run left them out or their names changed. Run the same benchmarks, or save a new baseline. |
| A profile fails to start | Check the operating system's permissions for `perf`, or install `heaptrack` or Valgrind. |

## What is missing

These would make the measurements more useful and don't exist yet:

- a scheduled run that keeps results from one fixed machine
- fixtures for the Python, JavaScript and Go grammars
