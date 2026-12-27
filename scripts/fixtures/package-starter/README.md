# Exercise a packaged starter before release

This local rehearsal for [#880](https://github.com/EffortlessMetrics/adze-swarm/issues/880)
tests a new user's arithmetic project outside the checkout. By default, it
installs the CLI by package name and exact version, then uses its generated
manifest unchanged.
It does not upload crates or qualify a release.

## Run from a clean commit

Use Python 3.11 or newer and the Rust toolchain in `rust-toolchain.toml`.
Choose two new directories with a common parent outside any checkout. Avoid
ancestor Cargo configurations that override registry sources or target paths.
For example, in a POSIX shell run the following from the repository root.

```sh
base="$(mktemp -d)"
python3 scripts/test_installed_starter.py -v
python3 scripts/prepare-starter-vendor.py --output "$base/packages"
python3 scripts/check-installed-starter.py \
    --vendor "$base/packages/vendor" --candidate "$(git rev-parse HEAD)" \
    --output "$base/check"
```

Both commands work offline with a populated Cargo cache. If preparation needs
third-party packages or index entries, pass `--fetch` to the preparation script
and use a new output path. The consumer run always uses a new offline Cargo
home. Keep the prepared directory to repeat the check with the same inputs.
Each run needs a fresh output directory. A debug install and a separate
consumer build can take several minutes. The installed CLI also compiles a
temporary parser. Prepare a fresh directory if an older one lacks the
serialization dependencies for that parser (for example, `postcard`).

## What a pass establishes

1. Cargo packaged every crate selected by `policy/release-graph.toml` from the
   same clean commit. The preparation script extracts normalized manifests,
   checks package versions and records member and archive checksums. A throwaway
   project uses paths to these extracted packages **only to vendor third-party
   dependencies**. No checkout dependency or patch is added to the starter.
2. The installed CLI created `starter λ's/calc` under a separate Cargo
   workspace. Cargo selected `calc` as the workspace root and resolved its
   version-only dependencies from the directory source. The script checks
   the selected library paths and checksums against the consumer lockfile.
   At each expected command exit the enclosing manifest must retain its
   original bytes, with no outer lockfile, target or other new sibling.
3. The original three tests passed before the script added `consumer.rs`.
   The example printed the exact precedence tree and rejected invalid input
   with a byte range, source line and caret. Three new tests compare typed
   values and document trees, check failed and recovered syntax including
   UTF-8 and CRLF, and distinguish integer conversion errors from syntax errors.
4. `adze parse src/grammar.rs INPUT --output document-json` ran from the
   starter with the installed binary. For `1 + 2 * 3` the document places
   multiplication inside addition. For `1 + @` the command exits successfully
   because it produced a document. The document reports a failed parse and
   two diagnostics at bytes `4..5` and `5..5`.
5. The same starter and target directory went through four grammar states.
   Subtraction first fails, then parses after an edit saved with LF.
   The broken and repaired grammars use CRLF on both hosts. The missing
   operand type `MissingOperand880` must break the build with exit 101.
   The diagnostic must point at its first character in `src/grammar.rs`.
   The repair accepts both `-` and a new `~` alias, catching a stale parser.
   The installed CLI reports a recovered document and two diagnostics
   for `9 ~ 2` before the repair. The same input must produce a clean
   subtraction tree with the new operator after the repair. The checks cover
   token kinds, source spans, error flags, messages and diagnostic locations.
   All six tests pass again. The lockfile, read-only README and other original
   files stay intact.

Inspect `packages/preparation.json` for source and archive identities. Each
step under `check/` retains its command, exit code and both output channels.
`check/rehearsal.json` appears after the final checks pass. For a failure,
start with the last step's `stderr.bin` and `stdout.bin`.

## Exercise the exact CLI from a local registry run

Use a trusted, fresh run of [the local release harness](../../../docs/release/candidate-receipt-plan-0.10.0.md).
The receipt and the checkout must identify the same reviewed candidate. The
rehearsal copies and **executes the retained binary**. Only use evidence you
just produced locally. Never point it at downloaded or untrusted artifacts.

In the **Local Release Receipt** workflow, opt in with `exercise_starter` on
both native platforms for the same `candidate_sha`. Select a dispatch ref and
candidate that include these scripts. Dry runs skip this step. After a full
local run, you can also use the same steps in a POSIX shell. Set `receipt` to
the new directory containing `receipt.json` and `adze-release-evidence/`.

```sh
base="$(mktemp -d)"
python3 -B scripts/prepare-starter-vendor.py \
    --from-local-receipt "$receipt" --output "$base/packages"
python3 -B scripts/check-installed-starter.py \
    --from-local-receipt "$receipt" --vendor "$base/packages/vendor" \
    --candidate "$(git rev-parse HEAD)" --output "$base/check" --with-config-dsl
```

This path requires all seven release checks to pass. The receipt, archive
inventory and `qualification.json` must agree. Before executing the CLI, the
rehearsal checks its host, image and compiled package hashes against the
installation lock and the served archives. A disagreement calls for a fresh
registry run from the selected checkout.

Preparation extracts the original
`.crate` files with their lockfiles and compares package and member checksums to
the archive inventory. As above, add `--fetch` to preparation if Cargo needs
third-party dependencies. The CLI comes from the same run's installation after
the private registry rewrites its manifests. The consumer uses the original
packages so its version-only manifest works without that registry. The CLI
version and `adze doctor` must pass before testing the generated starter.

For a hosted run, download `starter-rehearsal-<Linux|Windows>-<run-id>-<attempt>`
alongside the registry artifacts. Compare the source, tree, original package
hashes, document values and expected failures across hosts. Compare executable
and stream hashes against each platform's own evidence. A failed step can
leave partial logs. Require the final `check/rehearsal.json` and a successful
job. Its `local_install` field identifies the native receipt and verified build.
The rehearsal never changes the registry qualification.

## Try the configuration example

Use `--with-config-dsl` with either local command that runs
`check-installed-starter.py`. The workflow includes it when you select
`exercise_starter`. Use a clean checkout of the candidate so the sample,
driver and assertions match the reviewed revision.

The driver copies the [retry policy sample](../../../samples/config-dsl/README.md)
outside the checkout. It switches the two Adze path dependencies to exact
versions and compares the lockfile and Cargo metadata with the offline
packages. For a valid policy the application must print all three expected
values. For `65536` the CLI must produce a complete syntax document while
the application reports the `u16` conversion error at bytes `10..15`.
Check the direct `targets` edges on `Policy` in both documents. Each service
has its own edge with the same field ID, in source order. The comma and
whitespace have no field. Check each zero-based child index, including
trivia. Each field name must match the grammar and keep the same nonzero
`u16` ID across both documents. The numeric IDs may differ between
grammars. See the [vector projection contract](../../../docs/reference/generated-field-schema-transport.md).

A second consumer runs the sample's four edit phases in the same target
directory. First it rejects `backoff`, then it accepts that setting.
A deliberate `MissingBackoffType1138` error must stop the build before
any test runs. The repair accepts `delay`, a spelling the last working
parser rejected. The shared [Rust checks](../../../samples/config-dsl/tests/support/edit_debug_contract.rs)
verify the exact test names, exits and full output for each phase.

Inspect `config_dsl` in `check/rehearsal.json` for the command list and
file hashes. Compare the manifests, locks, inputs and per-phase tests under
`check/config/` with the command captures under `check/<label>/`. The
command list for the arithmetic starter remains separate. On failure, retain
the last command directory and fix the first error before starting a new run.

## Measure the starter edit loop

To collect advisory timings, add `--measure-starter RUNNER_CLASS` to either
local check above. Use the same clean commit, prepared packages, machine and
toolchain for each trial. Give the runner a descriptive label. For example,
after preparing the directory source in the first section, run

```sh
python3 scripts/test_installed_timing.py -v
python3 scripts/check-installed-starter.py \
    --vendor "$base/packages/vendor" --candidate "$(git rev-parse HEAD)" \
    --measure-starter developer-workstation --output "$base/trial-1"
```

Use a fresh output path for each repeat. Run at least three trials and keep
the directories, including failed attempts. A successful run adds `timing` to
`rehearsal.json` alongside the source commit, package hashes and exact Rust
and Cargo versions. Inspect each `timing-*/command.json` and the captured
streams to reproduce a result.

On GitHub, select **Local Release Receipt** and check `measure_starter`.
This runs the starter and configuration checks too. Timing is off by default
and dry runs skip the rehearsal. Use a dispatch ref and candidate that both
contain the timing support. Open the `starter-rehearsal-` artifact and
look under `check/` for the receipt, command logs and the edited project
in `timing/calc/`. The runner label identifies the hosted image family and
architecture. The physical machine may change between trials.

After the functional checks, the script copies the generated files and
lockfile as they were before the edits. It builds the `parse` example three
times with one job, the dev profile, default features, debug info disabled
and incremental compilation off. For each artifact it checks the optimization
level, debug info, debug assertions, overflow checks and test mode reported
by Cargo. It compares the library, dependency records and executable across
builds. Use a trusted build environment. Cargo's records omit settings such
as custom compiler flags.

Each `timing.builds` entry records one wall-clock duration in nanoseconds,
measured from launching Cargo through its exit. The install, initial lockfile
creation, test runs, evidence hashing and parser checks are outside that
interval.

| Build | What must happen |
| --- | --- |
| `cold` | Start with an empty target. Cargo must build every artifact. The operating system and package caches may already be warm. |
| `warm` | Reuse every artifact and run the identical executable. Both builds must reject `9 - 2` with the original diagnostics. |
| `edited` | Change only `src/grammar.rs` to add subtraction. Rebuild the library and example in place. The new executable must return `Sub(Number(9), (), Number(2))`. |

Every build of the example must still parse `1 + 2 * 3` with multiplication first.
Both the edited example and the [timing helper](timing.rs) must reject
`9 ~ 2` to distinguish this edit from the later repair. The helper checks
the exact subtraction tree on three warmups and 30 timed parses in one process.
`timing.repeated_parse` records the raw samples, median and sample standard
deviation in nanoseconds. Timing covers the typed parse and construction
of its result. It excludes program startup, checking the value, dropping
it and writing output. This measures full parses of a small expression.
It gives no incremental parsing, cold-machine or release-speed guarantee.

## Release boundary

The default check uses a directory source and a debug CLI. Preparation
omits per-archive lockfiles so Cargo can package the workspace together
despite development dependency cycles. It skips Cargo's per-crate package
verification. The starter creates a real lockfile before its first build
and uses `--locked` thereafter. The temporary CLI parsers resolve separately
from the same offline directory source. Their temporary lockfiles are not
part of the starter lockfile check. Keep this evidence separate from the
[release receipt plan](../../../docs/release/candidate-receipt-plan-0.10.0.md)
and its registry, locked CLI installation, command journals, platform checks
and qualification predicates. Both local records set
`package_first_qualified` to `false`.
