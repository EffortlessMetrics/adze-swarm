# Performance Baselines

Status: advisory
Owner: runtime/perf
Linked spec: ../specs/ADZE-SPEC-0014-performance-and-regression.md

This file is the release-readable index for Adze performance baseline policy.
It does not replace Criterion output, CI artifacts, or support-tier proof rows.

## Current Policy

Adze performance evidence is advisory unless a release checklist or support-tier
row explicitly names a blocking threshold and proof command.

Ordinary pull requests may compile benchmarks, but they do not run full Criterion
measurement by default.

The current product smoke receipt is:

```bash
cargo run -q -p xtask -- perf-receipt --profile product-smoke
```

It prints advisory proof commands; it does not execute a benchmark run by
itself and does not create a performance claim.

Use the receipt as an index in PRs, active-goal closeouts, and
release-candidate bundles. A valid closeout says which receipt profile was
printed, which commit or PR it belongs to, which follow-up commands were run,
and whether the evidence is advisory or blocking. For `product-smoke`, the
answer is advisory.

## Baseline Surfaces

| Surface | Status | Current evidence | Default PR behavior |
| --- | --- | --- | --- |
| parse only | advisory | benchmark inventory and compile-only receipts | compile-only when routed |
| `parse_document` | advisory | `document_projection` compile-only benchmark fixture | compile-only when routed |
| typed AST projection | advisory | `document_projection` compile-only benchmark fixture | compile-only when routed |
| typed CST projection | advisory | `product-paths` checked field traversal | manual |
| Tree-sitter projection | advisory | `product-paths` selected-tree construction and field access | manual |
| query matching | advisory | `product-paths` field query compilation and matching | manual |
| JSON projection | advisory | `document_projection` compile-only benchmark fixture | compile-only when routed |
| GLR ambiguity summary | advisory | `product-paths` generated streaming documents with tied alternatives | manual |
| diagnostics rendering | advisory | `product-paths` recovered document and separate UTF-8 error display | manual |
| tablegen codegen | advisory | `product-paths` table construction, compression and ABI emission | manual |
| TSLanguage ABI decode | advisory | `product-paths` checked generated language decode | manual |

## Product Smoke Receipt

The `product-smoke` receipt is the current release-readable performance proof
index. It maps product-facing benchmark slices to commands that can be run
locally, manually, or by scheduled evidence lanes.

| Surface | Receipt command category | Claim boundary |
| --- | --- | --- |
| parse only | `parse_bench --no-run` | compile health for fixture-backed parse benchmarks |
| `parse_document` | `document_projection --no-run` | compile health for document projection benchmarks |
| typed AST projection | `document_projection --no-run` | compile health only; no throughput claim |
| JSON projection | `document_projection --no-run` | compile health only; schema correctness is proven elsewhere |
| benchmark inventory | `verify_fixture_parsing` tests | benchmark metadata and fixture families are documented |

The receipt intentionally excludes stable claims for typed CST projection,
Tree-sitter projection throughput, query matching throughput, GLR ambiguity
summary throughput, diagnostics rendering throughput, stable memory use,
incremental performance, and release-blocking thresholds until each surface has
dedicated fixtures and support-tier proof.

## Measured Receipt (`--run`, #869)

### Measure generated product paths

Use `--profile product-paths` for the wider schema 2 run. The default
`product-smoke` profile writes schema 1 and reads its historical formats.
Keep the two series separate. Choose a clean committed source and a quiet
machine. Use a runner class that identifies the actual host configuration.
Run from the workspace root and save all three JSON files outside the checkout.

```bash
(
  set -e
  results=$(mktemp -d)
  printf 'Results in %s\n' "$results"
  runner=developer-workstation
  cargo test --locked -p adze-benchmarks --features product-paths \
    --bin perf_runner
  for run in first second third; do
    compare=()
    if [ "$run" != first ]; then
      compare=(--compare "$results/first.json")
    fi
    cargo run --locked -q -p xtask -- perf-receipt \
      --profile product-paths --run --runner-class "$runner" \
      --warmup 3 --iterations 30 --output "$results/$run.json" "${compare[@]}"
  done
)
```

Each invocation checks the three arithmetic expressions in release mode.
It verifies the generated engine selection, typed values, field edges,
selected alternatives, diagnostics and table facts before timing. The
runner checks all arithmetic JSON nodes against their source document.
Each timed operation includes disposal of its result. Read `origin` as
the fixture's source. A query on an LR document does not time the parser.

| Origin | Cases | Timed work |
| --- | ---: | --- |
| `deterministic-lr` | 18 | Four operations per arithmetic fixture, typed field access, selected-tree adapter, query compilation and matching, keyword parse and object conversion |
| `streaming-glr` | 5 | Required newline, recovered document, rendering an existing UTF-8 diagnostic, selected documents for shift/reduce and reduce/reduce |
| `grammar-builder` | 3 | Construct a pair table from a prepared grammar, compress the table, emit Rust ABI tokens |
| `generated-abi` | 1 | Decode the compiled choice grammar with its start identity |
| `cargo-release-cli` | 1 | One first and three subsequent launches of the Cargo-built `adze --version` |

Schema 2 keeps the ordered nanosecond samples for the 27 in-process cases.
The reader checks sample counts and recomputes the minimum, maximum, mean,
median and median absolute deviation. Integer means and midpoints round down.
Samples below the clock's resolution stay in the distribution as zero.
If either median is zero, comparison reports it without a percentage or verdict.
The CLI row keeps first-spawn time and all three later samples separately.
The reader verifies the case set, commands, fixture sizes and SHA-256 hashes,
query text, oracle labels and scope. The host record includes available parallelism and,
where available, Linux kernel release, reported memory and cgroup limits.
On Linux with cgroup v2 at `/sys/fs/cgroup`, the recorded limits are the
tightest readable memory cap and CPU quota per period from the current group
through the visible root. Group names are omitted. Hidden ancestors, competing
work and CPU affinity can further constrain a run.
A missing host detail is recorded as null. Use the same settings and compare
the spread and repeat medians before investigating a change. The 10% review
threshold is advisory.

These small fixtures exclude full imported-language throughput, alias-heavy
grammars, peak memory, allocation counts and incremental edits. The pair
grammar starts at the IR builder. Its emission time excludes Rust compilation.
Use the [installed starter measurement](#installed-starter-build-and-edit-costs-1128)
for build and edit costs. An ordinary developer run does not establish the
fixed-runner release baseline. No parser speed, memory or parity guarantee
follows from either profile.

### Measure twice

Run this Bash example from the root of a clean checkout. It creates a
fresh directory for the results, the Cargo target and intermediate builds.
The second run uses the same build directories. The parentheses keep the
environment changes local to these commands.

```bash
(
  set -e
  results=$(mktemp -d)
  printf 'Results in %s\n' "$results"
  export CARGO_TARGET_DIR="$results/target"
  export CARGO_BUILD_BUILD_DIR="$results/target"
  cargo run --locked -q -p xtask -- perf-receipt --profile product-smoke --run \
    --output "$results/first.json" --runner-class developer-workstation
  cargo run --locked -q -p xtask -- perf-receipt --profile product-smoke --run \
    --output "$results/replay.json" --runner-class developer-workstation \
    --compare "$results/first.json"
)
```

Require both commands to succeed. Keep both files. A repeat at the same
commit shows how much the measurements vary. The 10% comparison threshold
is advisory. See [what the four parser measurements include](../how-to/optimize-performance.md#benchmarking)
before comparing different revisions.

Before timing, `--run` requires exactly one passing release-profile
`verify_arithmetic_benchmark_fixtures_parse_with_arithmetic_grammar` test.
It checks the three fixture sizes, SHA-256 digests, ordered products and
tree values. The runner rechecks each document, diagnostics, typed AST and
JSON schema and tree. The receipt requires all twelve combinations of the
three fixtures and four surfaces (`parse`, `parse_document`, typed AST and
JSON projection), each once with the requested sample and warmup counts.

For CLI process startup, the harness uses the exact binary Cargo reports
for `adze-cli`, including with a custom `CARGO_TARGET_DIR`. All four
`adze --version` calls must report the manifest version. `cold_first_spawn_ns`
is the first launch after the build, which can reuse an existing binary.
`cargo_fresh` records whether Cargo reused its output. `warm_median_ns` is
the median of the next three launches. The harness hashes the CLI after
timing and records `cli_sha256`. Build and install time are excluded.

The harness holds the Cargo image open throughout the launches and checks
file identity, size and modification time around each one. A changed image
invalidates the run. It trusts existing Cargo cache contents. Start candidate
measurements in a fresh, isolated `CARGO_TARGET_DIR`, keep the build log
and check `cli_sha256` across repeats before comparing results.

A failed Git command or a change to HEAD, tree, tracked changes or lockfile
during measurement prevents receipt generation. Local dirty runs record
paths and a digest of the tracked diff. Use a clean checkout for the candidate.

In the smoke profile, `--compare` requires an intact product-smoke receipt. The tool checks the
baseline before timing, including fixture hashes, successful validation
and consistent sample counts and timing summaries. It recognizes the
original schema-1 receipts and the later locked receipts that added source
identity and fixture facts. Current receipts also require the grammar, CLI
digest, Cargo freshness and, for a dirty checkout, the tracked diff digest.
The recorded oracle command identifies which fields must be present.

The harness rejects output paths that alias the baseline, including
symbolic links and hard links. It
rechecks the reference before replacing the output. A difference in
environment, runner class or settings makes the comparison advisory only.

The JSON receipt records commit, OS/arch/CPU, Rust/Cargo versions, profile,
features, fixture bytes/SHA-256, warmup/iterations, per-case
min/median/mean/max, the full #869 manifest (every product path measured or
with an explicit deferred reason), comparison policy and limitations.

Historical baseline at `50ef3675` in `docs/perf/receipts/0.10.0-product-smoke-windows-x86_64.json`
(developer workstation, Windows x86_64, Rust 1.95.0, release). Limitations of
that baseline: it is **not** the named fixed-runner 0.10.0 baseline — that
remains deferred until a CX53/scheduled-release runner run is recorded; no
peak/allocation data; CLI starter is `--version` spawn only (no grammar
build, starter parse, cold Cargo cache or installed-package startup);
deterministic arithmetic only (GLR, recovered-invalid, UTF-8/multiline, CST,
query, diagnostics and tablegen surfaces are deferred in the manifest);
deterministic and GLR paths must be reported separately when GLR is added.

Observed finding in that baseline (verified with a second 1-iteration run):
`json_projection` median is ~0.12s / ~3.1s / ~27.7s for the 244B / 1,096B /
2,896B arithmetic fixtures while `parse` on the same fixtures is
~0.0001–0.001s — JSON projection is superlinear on this grammar and dominates
receipt wall time at the default 30 iterations. This is recorded as a
baseline fact only; no tuning is done here (correctness first, no
optimization without its own oracle and owner).

## Installed starter build and edit costs (#1128)

Follow [Measure the starter edit loop](../../scripts/fixtures/package-starter/README.md#measure-the-starter-edit-loop)
to add `--measure-starter RUNNER_CLASS` to the offline installed-package
rehearsal. This is a separate advisory experiment from `product-smoke`.
Compare the cold-target, no-change and single-grammar-edit builds separately.
Check the reported artifact reuse and the actual parse results before
comparing times. Each trial also records 30 in-process parses of the edited
grammar after three warmups.

For a native rehearsal, the [manual workflow](../release/candidate-receipt-plan-0.10.0.md)
accepts `measure_starter` on Linux and Windows. Read the raw samples under
`timing.repeated_parse` in `check/rehearsal.json`. The hosted runner label
alone cannot establish repeatability on fixed hardware.

Repeat at least three times with fresh output directories and the same
source, packages, runner class, resource limits and toolchain. Report each
build series with its range and median. Keep the parse samples and dispersion
per trial. A single result cannot establish a threshold. The measurements
exclude installation, dependency download, CLI process startup and
incremental parsing. Keep the rehearsal and original installation receipts
together when using a local registry installation.

## Receipt Fields

A comparable performance receipt should include:

- commit or PR;
- command;
- machine or runner class;
- operating system and architecture;
- Rust version;
- profile and feature flags;
- fixture family and fixture size;
- benchmark group and case;
- current measurement;
- baseline measurement when available;
- threshold, if enforced;
- advisory or blocking status.

## Runner Classes

| Runner class | Baseline use |
| --- | --- |
| developer workstation | local investigation only |
| GitHub-hosted Linux | portable advisory smoke |
| CX43 / rust-small | small compile/check and bounded smoke |
| CX53 / rust-large | candidate for heavier Linux benchmark lanes |
| scheduled release runner | future release-comparable baseline |

Cross-runner comparisons are advisory unless a release policy says otherwise.

## Blocking Thresholds

No blocking performance thresholds are active.

Before a threshold can block a PR or release, it must have:

- a fixture correctness oracle;
- a stable runner class;
- a documented command;
- a documented threshold and override path;
- a support-tier or release-checklist entry.

## Current Proof Commands

Compile-only benchmark health:

```bash
cargo bench -p adze-benchmarks --no-run
```

Product smoke receipt:

```bash
cargo run -q -p xtask -- perf-receipt --profile product-smoke
```

Document projection benchmark compile health:

```bash
cargo bench -p adze-benchmarks --bench document_projection --no-run
```

Fixture-family inventory guard:

```bash
cargo test -p adze-benchmarks --test verify_fixture_parsing verify_benchmark_fixture_families_are_documented -- --exact --nocapture
```

Benchmark inventory guard:

```bash
cargo test -p adze-benchmarks --test verify_fixture_parsing verify_benchmark_inventory_is_exhaustive -- --exact --nocapture
```

Source-of-truth guard:

```bash
cargo run -q -p xtask -- check-doc-artifacts --mode blocking
```

## Non-Claims

The current baseline policy does not claim:

- stable throughput;
- stable memory use;
- stable incremental parsing performance;
- cross-runner comparability;
- Tree-sitter performance parity;
- release-blocking regression thresholds.

## 2027-01-01 `adze-engine` and Tree-sitter's C library at `e34b3a51` (#876)

Status: advisory. One JSON document on a shared 4-core cloud container that was
busy with other builds. This is no baseline and no claim for other grammars.

The [receipt](receipts/adze-engine-json-linux-x86_64-20270101.json) has the
machine, versions and all times of three runs. Each time is the shortest of 60
rounds, in milliseconds. Both libraries run in the same process, in turn. The
document has 1,000,104 bytes and comes from `engine/parity/src/texts.rs`.

| Case | C 0.27.3 | `adze-engine` | C / engine |
| --- | --- | --- | --- |
| parse | 174.6 to 186.1 | 49.2 to 50.5 | 3.5 to 3.7 |
| walk all nodes | 32.8 to 43.9 | 20.5 to 21.6 | 1.5 to 2.1 |
| run a query | 158.1 to 167.8 | 46.9 to 57.2 | 2.9 to 3.5 |
| parse after an edit | 17.1 to 18.2 | 9.8 to 10.4 | 1.7 to 1.9 |
| delete tree and parser | 45.3 to 51.4 | 0.01 | not comparable |

The engine frees a tree as a whole, so the last row says nothing about work that
moved elsewhere.

```bash
cargo run --release --locked --manifest-path engine/parity/Cargo.toml --example timing -- 60
```

`cargo test --locked --manifest-path engine/parity/Cargo.toml` checks that both give
the same results for other documents of the same kind.

## 2026-12-14 Re-measure at `0edea50b` (#869, developer workstation)

Status: advisory. This run is **not** the named fixed-runner 0.10.0 baseline and
none of the numbers below is a throughput, memory, Tree-sitter parity or
incremental claim. It exists to (a) replace the stale 2026-11-29 JSON projection
number with a current measurement, (b) quantify how much a pinned runner still
has to supply, and (c) record two harness defects found while doing it.

| Receipt | What it is | Claim boundary |
| --- | --- | --- |
| `receipts/0.10.0-product-smoke-windows-x86_64-ryzen9-9950x3d-20261214-run1.json` | 13 cases at `0edea50b`; disturbed first run retained as noise evidence | advisory; not a fixed-runner baseline |
| `receipts/0.10.0-product-smoke-windows-x86_64-ryzen9-9950x3d-20261214-run2.json` | replay of run1 with `--compare` | advisory; repeatability only |
| `receipts/0.10.0-product-smoke-windows-x86_64-ryzen9-9950x3d-20261214-run3.json` | replay of run2 with `--compare` | advisory; repeatability only |

### Source, corpus and machine identity

| Field | Value |
| --- | --- |
| source commit | `0edea50b7081045b978af3db91e7f173a870aec9` (`origin/main` at fetch time; a commit on `main`) |
| source tree | `3b043523c0354da691b1432a6e2f47b0bf93b735` |
| `Cargo.lock` SHA-256 | `b43d4e47a109daa91497d4f16a6df418733976909a7f9b088a9d4d89cff53472` |
| tracked tree | clean during all three runs (no tracked modifications) |
| CPU | AMD Ryzen 9 9950X3D, 16 cores / 32 threads, 4300 MHz max; `PROCESSOR_IDENTIFIER` = `AMD64 Family 26 Model 68 Stepping 0, AuthenticAMD` |
| memory | 265,932,696 KB visible (~253.6 GiB) |
| OS | Microsoft Windows 11 Pro, version 10.0.26300, build 26300, x86_64 |
| toolchain | `rustc 1.95.0 (59807616e 2026-04-14)`, `cargo 1.95.0 (f2d3ce0bd 2026-03-21)`, `git 2.54.0.windows.1` |
| runner class recorded | `developer-workstation:ryzen9-9950x3d-win11-26300` |

This machine is a developer workstation, not a fixed runner: it is not
registered with the repository, is not exclusive to this workload, and has no
pinned power plan, scheduling or background-load control.

### Commands (verbatim)

```bash
cargo run -q -p xtask -- perf-receipt --profile product-smoke --run \
  --iterations 30 --warmup 3 \
  --runner-class developer-workstation:ryzen9-9950x3d-win11-26300 \
  --output docs/perf/receipts/0.10.0-product-smoke-windows-x86_64-ryzen9-9950x3d-20261214-run1.json
# same command, run 2 wrote -run2.json with --compare <run1>, run 3 wrote
# -run3.json with --compare <run2>. The compare inputs were the same JSON
# later committed as run1/run2 (temp paths at run time).
```

Correctness oracle the harness runs before timing (also in the receipt):

```bash
cargo test -q -p adze-benchmarks --test verify_fixture_parsing \
  verify_arithmetic_benchmark_fixtures_parse_with_arithmetic_grammar \
  -- --exact --nocapture
```

Independent untimed oracle (see finding 6 for the required profile):

```bash
cargo test --locked --release -p adze-benchmarks --bench glr_performance_real -- \
  --test '^arithmetic_parsing/parse/(small|medium|large)$'
```

### Corpus

Generated arithmetic parser (`adze-example`, pure-rust), same fixtures as the
committed baseline; the hashes match byte for byte, so the corpus is unchanged:

| Fixture | Bytes | SHA-256 | Ordered products | Tree value |
| --- | ---: | --- | ---: | ---: |
| `arithmetic/small.expr` | 244 | `c6d4cbd292e889f0e9bf0a7877330be9569d8d86a602b715c0d3a7e484361e22` | 25 | -22749 |
| `arithmetic/medium.expr` | 1096 | `0e49d0798c555f9775392f3f44f57fc12122f182b9fd442a45f268bf727b1d3b` | 100 | -1363499 |
| `arithmetic/large.expr` | 2896 | `86edd53ad207527dc874fa537f708a75172f69b92df6e1ca3fb447ead9a45c6f` | 250 | -21021249 |

Assertions that must hold regardless of timing: the complete left-associated
tree `1 - (2 * 3) - (4 * 5) - ...`, both factors in order for every product, and
the value above; `parse` and `parse_document` succeed; zero diagnostics; typed
`Expression` projection succeeds; JSON projection carries `schema` and `tree`.

### Results (medians, milliseconds)

| Surface | Fixture | 2026-11-29 baseline | run1 | run2 | run3 |
| --- | --- | ---: | ---: | ---: | ---: |
| `parse` | `arithmetic/small.expr` | 0.118 | 0.128 | 0.133 | 0.128 |
| `parse_document` | `arithmetic/small.expr` | 0.145 | 0.140 | 0.111 | 0.141 |
| `typed_ast_projection` | `arithmetic/small.expr` | 0.057 | 0.050 | 0.047 | 0.051 |
| `json_projection` | `arithmetic/small.expr` | 116.299 | 2.729 | 3.207 | 2.625 |
| `parse` | `arithmetic/medium.expr` | 0.447 | 0.444 | 0.456 | 0.416 |
| `parse_document` | `arithmetic/medium.expr` | 0.425 | 0.380 | 0.392 | 0.400 |
| `typed_ast_projection` | `arithmetic/medium.expr` | 0.240 | 0.197 | 0.197 | 0.201 |
| `json_projection` | `arithmetic/medium.expr` | 3142.745 | 16.664 | 17.711 | 11.161 |
| `parse` | `arithmetic/large.expr` | 0.996 | 1.531 | 1.041 | 0.979 |
| `parse_document` | `arithmetic/large.expr` | 0.992 | 5.894 | 1.631 | 1.485 |
| `typed_ast_projection` | `arithmetic/large.expr` | 0.564 | 0.486 | 0.499 | 0.516 |
| `json_projection` | `arithmetic/large.expr` | 27699.184 | 48.364 | 42.069 | 35.623 |

CLI starter (`adze --version` process spawn of the release binary):

| Run | cold (first spawn after a relink) | warm (median of 3) |
| --- | ---: | ---: |
| 2026-11-29 baseline | 854.3 ms | 22.81 ms |
| run1 | 246.1 ms | 19.50 ms |
| run2 | 233.3 ms | 9.27 ms |
| run3 | 12.7 ms (not cold: build was a no-op) | 10.05 ms |

### Findings

1. **The committed JSON projection baseline is stale, not comparable.**
   `json_projection` medians moved from 116 ms / 3.14 s / 27.7 s to 2.6-3.2 ms /
   11.2-17.7 ms / 35.6-48.4 ms on the same fixtures, i.e. roughly 36-44x /
   177-282x / 573-778x. The projection construction changed after the baseline
   was recorded
   (`cc60d35d` iterative JSON rendering, `3370919b` scaling bounds,
   `07331055` iterative document conversion, `cfd8f4c7` named flags). Treat the
   old `json_projection` rows as historical; do not compare them to current code
   as a regression signal.

2. **This class cannot support the 10% comparison policy.** Consecutive runs of
   the same binary on the same corpus differ by far more than the threshold:
   `json_projection/medium` -37.0%, `json_projection/large` -15.3%,
   `parse_document/small` +27.5% (run2 to run3); `parse/large` -32.0% and
   `parse_document/large` -72.3% (run1 to run2). Run1 was visibly disturbed:
   `json_projection/large` max 393 ms against a 48 ms median, `parse/large` mean
   9.26 ms against a 1.53 ms median. Noisy neighbours on a shared workstation are
   the likely cause; the point is that the receipt cannot distinguish them from
   a real change.

3. **`parse_document/large` shows no regression once dispersion is accounted
   for.** Runs 1-3 report 5.89 / 1.63 / 1.49 ms against 0.99 ms in the baseline,
   but three follow-up `perf_runner --warmup 3 --iterations 10` probes on the
   same binary gave 0.96-1.02 ms. This is dispersion, not a finding; a pinned
   runner must decide it.

4. **Cold CLI is only meaningful after a relink.** The harness defines cold as
   the first spawn after the release build. A no-op build leaves the binary warm
   in the file cache: run3 measured 12.7 ms while run1/run2 (which followed a
   full build and a forced relink) measured 246/233 ms. The harness at
   `0edea50b` lacked Cargo freshness data. Preserve the build log alongside
   the receipt to establish any claim about relinking.

5. **The committed 2026-11-29 receipt is not reproducible from `main`.**
   Its `commit` field (`50ef3675...`) is not an ancestor of `main`; it exists
   only on `swarm/perf-869`, and the file was landed by `f231c25b`. It also
   records no source tree and no lockfile hash, so a reader cannot tell which
   code it measured. The harness now records a `source` block (commit, tree,
   tracked-dirty status, `Cargo.lock` SHA-256), passes `--locked` to the cargo
   invocations it runs, and copies the oracle's fixture facts into
   `oracle_facts`; those
   fields appear in receipts produced after this change, not in the three
   receipts below (they were generated at `0edea50b` with the harness as of that
   commit, which is what makes them reproducible from `main`).

6. **The 2026-12-14 untimed oracle crashed in the default profile.**
   `cargo test --locked -p adze-benchmarks --bench glr_performance_real -- --test
   '^arithmetic_parsing/parse/(small|medium|large)$'` validates `small` and
   `medium`, then dies validating `large` with exit `0xC00000fd`
   (`STATUS_STACK_OVERFLOW`) on the 1 MiB main-thread stack: the debug-profile
   typed parse of the 250-level left-associated chain overflows. Adding
   `--release` makes it pass: `Success` for all three IDs with exit 0. The
   harness oracle
   (`verify_arithmetic_benchmark_fixtures_parse_with_arithmetic_grammar`) passes
   in the default profile because libtest runs tests on a larger stack
   (`1 passed; 0 failed; 0 ignored; 9 filtered out`, 0.12 s). Any fixed-runner
   run book must use the `--release` form (or a larger stack), and the debug
   crash should be owned by the benchmark/grammar owner; it is recorded here, not
   fixed.

7. Still deferred and explicitly unmeasured: installed-package and cold product
   path (the oracle necessarily warms the grammar before timing), peak/allocation
   memory, typed CST, Tree-sitter projection, query, diagnostics, GLR ambiguity,
   table generation/ABI, and incremental edit.

### Fixed-runner availability (readback, 2026-12-14)

No fixed runner is reachable from this lane:

- `gh api repos/EffortlessMetrics/adze-swarm/actions/runners` ->
  `{"total_count":0,"runners":[]}`; the organization runner endpoint is not
  readable from this account.
- `.github/workflows/` has no perf-receipt lane; `criterion-smoke.yml` and the
  pure-rust dispatch only compile benchmarks, and neither its label nor hosted
  smoke output qualifies a fixed runner (see the candidate receipt plan).
- `docs/ci/runner-classes.md` lists CX53/rust-large as planned and quarantined
  for the required route; no perf label, group or single-slot pinning is
  registered.

Consequently these receipts are a harness-readiness artifact and an advisory
re-measure, **not** the named fixed-runner 0.10.0 baseline.

What the fixed-runner run must still supply, beyond these receipts:

- runner identity: runner ID/name, registration label and group, single-slot
  exclusivity (nothing else scheduled on the host during the run);
- machine control: AC power, performance power plan, no background agent or
  on-access AV scan during timing, and a documented CPU model/core count;
- source identity: frozen commit `C` on the landed history, its tree, a clean
  tracked tree, and `Cargo.lock` SHA-256 (the harness now records all four);
- at least three repeats with fixed `--iterations`/`--warmup`, and a reported
  median plus dispersion (the receipt stores min/median/mean/max per case);
- cold versus warm kept separate, including whether the CLI build relinked;
- peak/allocation memory or an explicit `not measured`;
- the installed-package journey from the release lane, which this harness does
  not perform;
- GLR, CST, query, diagnostics, tablegen/ABI and incremental surfaces either
  measured with their own oracles or left deferred in the manifest.

Run book for that machine (same shell, same frozen checkout):

```bash
C=$(git rev-parse HEAD)
test -z "$(git status --porcelain --untracked-files=no)"
cargo test --locked --release -p adze-benchmarks --bench glr_performance_real -- \
  --test '^arithmetic_parsing/parse/(small|medium|large)$'
cargo run --locked -q -p xtask -- perf-receipt --profile product-smoke --run \
  --iterations 30 --warmup 3 --runner-class <registered-runner-class> \
  --output docs/perf/receipts/0.10.0-product-smoke-<runner>-<date>-run1.json
# repeat twice, each with --compare <previous receipt>
```

