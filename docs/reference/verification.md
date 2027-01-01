# Verify an Adze change

Start with the user's input and the output that would convince you the fix
worked. Choose the section that tests that claim. For review, keep the
[same thread](../../.agents/skills/adze-directed-review/SKILL.md) through
reproduction, repair and verification.

## Local and hosted builds disagree

First check the source and build context from the failing checkout.

```sh
git rev-parse HEAD HEAD^{tree}
git status --short
rustc -vV
cargo -V
cargo metadata --locked --format-version 1 --no-deps
```

Compare the package's manifest path, features, target, profile and flags.
Inspect `target_directory`, any separate Cargo build directory and the
working directory of nested builds. For example, if the compiler says
`OwnerProjection` lacks a field that exists in this worktree, check which
copy of `adze-tablegen` the consumer loaded. Sharing a target directory
between source revisions can reuse an incompatible artifact.

Even in one checkout, a standalone example and the main workspace can
write different feature sets to `deps/libadze.rlib`. If `ts_compat` vanishes
after running the standalone cookbook, check whether both builds used
the same target or build directory. Use Cargo's per-workspace defaults
or run [`just cookbook`](parser-cookbook.md#proof) to keep them separate.

To isolate that question on Unix, run a focused check with both directories
fresh. Keep the paths until you have saved the outputs you need. On Windows
use a new temporary directory and the same two Cargo overrides.

```sh
scratch=$(mktemp -d) || exit 1
CARGO_TARGET_DIR="$scratch/target" CARGO_BUILD_BUILD_DIR="$scratch/build" \
  cargo test --locked -p adze --features pure-rust --test generated_schema_transport
```

If the failure disappears, compare the two artifact paths before changing
source. Keep other workers' caches intact. Use the same target intentionally
when testing whether a grammar edit invalidates generated output. Include a
new input that the original parser rejects and the rebuilt one accepts.

## Review combined changes

When two changes edit a workflow, inspect the combined file against both
parents. For a two-parent merge checked out at `HEAD`, run these commands.

```sh
git show -s --format='%H %T %P' HEAD
git diff HEAD^1 HEAD -- .github/workflows scripts
git diff HEAD^2 HEAD -- .github/workflows scripts
python3 scripts/test_evaluate_required_result.py
```

For a squash, use the actual integration parents recorded by the queue.
Keep the reviewed source head, tested group and landed commit distinct.
Compare their trees and identify the changes contributed by other members.

Consider an upgrade test and a receipt check added to the same Windows job.
Both commands must survive in the right order, with their original filters
and exit handling. In a disposable checkout, omit each command in turn
and rerun the workflow tests. A test that only counts commands could miss
a duplicated step. Check the hosted run for the intended test names and
outcomes. Local workflow tests alone cannot establish native execution.

### Isolate Git fixtures

If a path test fails only in a hook, check which index Git selected. A hook
can pass `GIT_DIR`, `GIT_WORK_TREE` or `GIT_INDEX_FILE` to subprocesses even
after a directory change. Use `init_git_fixture` for the commits and pass
its environment to the script that reads them. Keep signing, templates
and ignore settings local to the developer's own checkout.

In a container where PID 1 leaves exited children behind, detached Git
maintenance can consume process slots on every run. The fixture disables
automatic maintenance for its short-lived repositories. Run these checks
to verify the caller's staged changes survive and inspect a real commit
through Git Trace2.

```sh
python3 scripts/test_evaluate_required_result.py \
  WorkflowWiring.test_git_fixture_leaves_the_callers_index_alone \
  WorkflowWiring.test_git_fixture_commits_without_automatic_maintenance
```

## Check the selected tests

A test binary can compile and exit successfully with zero tests. For example,
the native failure fixture requires `runtime-e2e` in addition to the parser
features. From the repository root, run the complete target.

```sh
cargo test --locked -p adze --features pure-rust,glr,runtime-e2e \
  --test native_failure_facts_1030
```

Check for the streaming route, single extraction and syntax failure cases.
When comparing several suites, retain each binary's identity and the tests
that ran. Two runs of one six-test binary can look like two six-test suites.

Inspect each `#[ignore]` reason before running a case directly. The
[lock fixture](../../xtask/src/local_registry_lock_fixture.rs) starts its
own ignored child with prepared inputs. Run the parent test. In contrast,
the following independent Linux case needs `strace` with child tracing and
fault injection. Expect one executed test on a capable host.

```sh
cargo test --locked -p adze-cli --test runner_cache_process_contract -- \
  --ignored --exact test_runner_refuses_denied_pidfd_before_starting_cargo
```

### Retain a proof from the right checkout

Run `cargo xtask proof run` inside the workspace you want to check. It
uses `cargo locate-project --workspace` at run time. This matters when
two worktrees share an xtask binary. Relative manifest paths in the test
command start at that workspace root. Proof subprocesses discard Git
repository and index overrides inherited from hooks, so the recorded
commit and status come from the checkout being tested. Keep build and
output directories separate between worktrees and use a fresh output
path for each attempt.

From a clean Adze checkout, run the [projection canary](../../xtask/src/proof.rs)
and check the saved result. The following Bash example writes outside the
checkout.

```bash
set -euo pipefail
out=$(mktemp -d)
# Compare against this checkout even when a hook exported another one.
(
  unset GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE
  unset GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES
  git rev-parse HEAD
)
cargo xtask proof run --out "$out"
cargo xtask proof validate --require-ignore-intent --receipt "$out/proof-receipt.json"
```

Check that `source_tree` in the JSON matches the commit above and says
`(clean)`. Check the features, executable and selected test name. The
default command should run one projection test with one pass. Keep the
receipt with `raw-output.log`. Validation rechecks that saved attempt.
It cannot show that another checkout or a newer commit passed. If the
workspace lookup fails, check your current directory and Cargo manifest
before trying again.

### Move a saved proof

Copy the JSON and its log together. For example, continue the Bash session
above to verify a second copy while the original still exists.

```bash
copy=$(mktemp -d)
cp "$out/proof-receipt.json" "$out/raw-output.log" "$copy/"
cargo xtask proof validate --require-ignore-intent --receipt "$copy/proof-receipt.json"
```

The JSON field `raw_output_layout` identifies which file the reader checks.

- `adjacent` means the log must be a regular file named `raw-output.log` beside
  the JSON. The default writer and a custom `--ledger` in the output directory
  use this layout. A missing or damaged copy fails validation even when
  the original is intact. A symlink to the original also fails.
- `separate` means the writer put the ledger in a different directory.
  Validation uses the absolute `raw_output_ref` recorded there. The log
  path must be valid UTF-8. Keep that log in place. For portable results,
  put both files in the same directory when running the command.
- Older receipts have no layout field. The reader checks a sibling log
  when present and otherwise uses the stored path. Keep a legacy split
  ledger away from unrelated files named `raw-output.log`. An old receipt
  alone can still refer to another directory. Rerun into a fresh output
  directory for a self-contained pair.

To reproduce the original mix-up, keep the first directory intact and
truncate **only** the copied log. Validation of the copy must fail with a
SHA-256 mismatch. The original must still pass.

### List package-wide tests with less disk space

A normal enumeration keeps Cargo's cached builds. If those builds fill
your disk, give the test an existing directory on a volume with room for
one group. It compiles each [group](#run-package-wide-support-checks) in
its own temporary subdirectory and removes it before starting the next.
You trade a warm cache for lower peak storage. The outer Cargo invocation
still uses its usual target and build directories.

```bash
(
  set -eu
  ADZE_ENUMERATION_BUILD_ROOT=$(mktemp -d)
  export ADZE_ENUMERATION_BUILD_ROOT
  cargo test --locked -p xtask --test package_wide_enumeration -- \
    --exact test_package_wide_rows_enumerate_at_least_one_test --nocapture
  rmdir "$ADZE_ENUMERATION_BUILD_ROOT"
)
```

Expect one passing harness test and 30 `ENUMERATED` lines with nonzero
counts. This only lists tests. Use the workflow or the commands below to
run them and check the saved results.

### Run package-wide support checks

For the package-wide commands in [Support tiers](../status/SUPPORT_TIERS.md),
use a full, clean Git checkout and a fresh output path outside it.
The command refuses paths marked `assume-unchanged` or `skip-worktree`
because those flags can hide edits. It leaves your index flags alone.

This example runs the conflict and ambiguity filters, then checks the
saved results without running the test executables again.

```bash
set -euo pipefail
evidence=$(mktemp -d)
cargo xtask proof package-wide --group glr-core --out "$evidence/core"
cargo xtask proof package-wide --group glr-core --out "$evidence/core" --check
```

Choose `--group all` to run all 30 distinct commands in sequence. Allow
time for several full builds. The [pinned row numbers](../../xtask/tests/support/package_wide_ledger_rows.rs)
give each result a stable directory name, such as `05/proof-receipt.json`
and `05/raw-output.log` for the conflict filter. Keep both files per row
and the top-level `SHA256SUMS`. The runner writes this list of receipt
hashes after all selected commands, executable checks and cleanup succeed.
Pass the same `--group` when checking it. A partial run can have valid
individual receipts but cannot pass the group check.

| Group | Rows | What runs |
| --- | --- | --- |
| `basics` | 00–03 | Downstream consumer, Python, the standalone example and a JavaScript reference |
| `cli` | 04 and 15–29 | Help, tutorials, init, project checks and document output |
| `glr-core` | 05–06 | Conflicts and ambiguity |
| `tablegen` | 07 | Typed CST generation |
| `runtime-glr` | 08 | GLR with end-to-end runtime tests |
| `parse-errors` | 09 | Runtime parse errors |
| `scanners` | 10–13 | External scanner suite and three exact cases |
| `incremental` | 14 | Reparse fallback metadata |

The runner puts each group's Cargo build and target files under a private
temporary directory on the output volume. It requests nonincremental builds
without debug information. Package overrides can affect those defaults.
The runner verifies the executables and removes the temporary build at
the end of the group. Earlier logs remain available if a later row fails.
Use a fresh output path to retry.
The standalone example has its own lockfile. Before an offline run,
fetch its dependencies with `cargo fetch --locked --manifest-path example/Cargo.toml`
as well as the workspace dependencies.

`--check` requires the same clean commit, rustc version and command
arguments. It rechecks the saved selection, ignored tests and process
outcomes against the raw log. It does not reconstruct removed binaries
or prove a different commit. Some filters overlap. Count the commands
and each row's results separately. Passing these checks leaves the
static quarantine and support tiers unchanged.

### Download package-wide results

To collect all 30 results on Linux, go to **Actions** in the swarm
repository. Select [Package-wide support proof](../../.github/workflows/package-wide-proof.yml)
and **Run workflow**. Choose the reviewed branch or tag. This manual job
records the commit and tree it checks out. Compare both to your candidate
before using the results.

Open a successful run and download the `package-wide-success-…` artifact.
Extract it outside the checkout. In a clean checkout of the recorded commit,
using the recorded Rust toolchain, run

```bash
cargo xtask proof package-wide --group all --out /path/to/extracted-artifact --check
```

The extracted directory must contain `SHA256SUMS` and the numbered row
directories. A failed run may upload partial logs for diagnosis. A
successful manual run applies only to its commit. Merge queue checks and
package installation checks have separate evidence.

### Check the CLI reference

On Linux and Windows, Product Proof checks the
[packaged command table](../../cli/README.md#command-reference), projection
names, help, usage errors, log filtering and verbose JSON output.
Each check selects one test by its exact name.
For example, to reproduce the help check on Linux, run

```sh
python3 scripts/run-required-test.py --label "Linux CLI command help" \
  -- cargo test --locked -p adze-cli --test cli_test test_cli_help_for_every_command -- --exact
```

A mistyped filter can leave Cargo successful with zero tests. The wrapper
rejects that result. Check usage text against the invoked filename because
Clap can print `adze.exe` on Windows. See the
[full local selection](../status/API_SURFACE_0.10.0.md#f4--cli-commands-options-and-exit-status)
for the other parser and process tests.

### Check a required test suite

For doctor, grammar diagnostics, watch mode, grammar documentation and the
Windows starter, Product Proof checks the names in
[`scripts/required-test-suites.json`](../../scripts/required-test-suites.json).
Run a whole doctor target with captured output. For example, on Linux run

```sh
python3 scripts/run-required-test.py --label "Linux doctor_cli" \
  --required-suite linux-doctor-cli -- cargo test --locked -p adze-cli \
  --test doctor_cli -- --format pretty --test-threads=1
```

Each listed test must pass once. New passing tests work without a count
change. To make a new regression case mandatory, add its full libtest name
to the relevant list. Windows runs the shared doctor CLI cases and the
Windows additions. Linux also checks the Unix symlink and write access
cases in `grammar_docs`. Only the Windows starter selection may filter
unrelated tests in its larger xtask binary.

A missing name may indicate a renamed test, a platform condition or a wrong
selector. Compare the missing and additional names in the log. For a deliberate
rename, verify the same behavior is still covered and update the list with the
test. Check the guard and the workflow together.

```sh
python3 scripts/test_run_required_test.py
python3 scripts/test_evaluate_required_result.py
```

## Lint and test the code that changed

For a unit-test helper in `runtime/src`, use
`cargo clippy --locked -p adze --all-targets -- -D warnings`.
A library-only lint omits the test build. A named integration test compiles
the library as a dependency, which can also miss the helper.

To reproduce the eight-crate lint from
[the supported script](../../scripts/ci-supported.sh), including its feature
unification, run the following from the repository root.

```sh
cargo clippy -p adze -p adze-macro -p adze-tool -p adze-common \
  -p adze-ir -p adze-glr-core -p adze-tablegen -p adze-engine --all-targets -- -D warnings
```

This runs only the lint. Use `just ci-supported` for the selected local
aggregate. Record the actual tests, features, ignored cases and exit codes.
Keep these separate from hosted PR admission and from the tests that ran
on the [merge group](queue-admission.md).

| Change | What to check independently |
| --- | --- |
| Generated extraction | A wide list and a deep expression. Check exact values and drop below the limit, refusal above it, and whether the syntax document remains complete. Exercise a real generated grammar on the claimed backend. |
| Unicode handling | Try `日λ!`. The exclamation mark starts at byte 5 and follows three terminal cells. Check a tab, a combining mark and a missing token at EOF. |
| API inventory | Change a signature to a same-named type from a different module. Then rename only its private import. Only the first edit should change the public signature. |
| Runner cleanup | After the command returns, can a descendant still hold a file or pipe? Check promptly on the affected OS. Preserve timing and load when a repeat passes. |

## Replay the generated parsers

To check [#1071](https://github.com/EffortlessMetrics/adze-swarm/issues/1071)
on Linux, use a clean checkout, Python 3.11 or newer, GNU `timeout` and
util-linux `prlimit`. From the repository root, run the
[bounded replay](../../fuzz/replay_generated.py) in a new directory.

```sh
work=$(mktemp -d) || exit 1
export CARGO_TARGET_DIR="$work/target" CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
python3 fuzz/replay_generated.py "$work/receipt"
```

Add `--offline` with a warm Cargo cache. Keep `replay.log` and
`build.jsonl` together. They identify the revision, working changes,
compiler, locked dependencies, build profile, features, executables,
corpus digest, commands and outcomes. The runner checks Cargo's selected
artifacts and requires five distinct executable paths and SHA-256 digests.
Two suites each have seven tests, so a repeated executable could pass the
count check twice. It uses the [required-test guard](../../scripts/run-required-test.py)
for each complete suite. Check for a zero exit and the final
`complete suites=5 passed=37` line. A timeout, cancellation, missing target,
failed initialization, crash or truncated run cannot establish a pass.

| Target | Tests | Evidence |
| --- | ---: | --- |
| `corpus_replay_1071` | 8 | Twelve [original files](../../runtime/tests/corpus_1071), 32 property cases with seed 1071, generated and fixed-token controls, rejected fixture initialization and a deliberately wrong expected value |
| `streaming_replay_invariants` | 9 | Batch boundaries, actual streaming driver, malformed input, EOF and multiparse selection |
| `reliability_campaign` | 6 | 39 rows, ten observations per row, typed values, document structure, points, fields, optional and repeated elements |
| `reliability_streaming_glr` | 7 | Dispatch, ambiguous growth, parser reuse after failure and constructed aliases with matching and distinct visible IDs |
| `reliability_bounded_nesting` | 7 | Typed depth 1024, a 1,000-term sum, refusal above it, flat documents through depth 4096 and drop |

For the [generated controls](../../runtime/tests/support/generated_corpus.rs),
look for 11 rows each on arithmetic LR and conflicted streaming GLR.
The first generated GLR document changes the process route marker from
unset to `StreamingDriver`. For `1*2*3`, LR groups the first two numbers and
the streaming grammar selects the right-nested alternative. Both typed
entry points must return the expected value for their grammar.
`11_invalid_bytes.bin` counts once as unsupported by both string APIs.
Only the byte parser receives those bytes. The legacy fixed-token route
and the [root fuzz replay](../../fuzz/replay.py) have separate coverage.

Each original file is limited to 4096 bytes. The separate nesting test
constructs up to 8193 bytes. The build has 20 minutes. Each single-threaded
test executable shares a 20-second deadline across its cases and a 1 GiB
address-space limit. The full test phase has 120 seconds. GNU `timeout`
normally reports exit 124 when it stops a suite. The streaming
driver's explicit refusal of a 200-operand ambiguous sum is a checked
parser result. A bare driver returning a partial root on truncated input
still requires the generated parser to reject it.

To isolate the original inputs for debugging, run the following Rust test.
This focused command omits the Linux watchdog and the other four suites.

```sh
cargo test --locked -p adze --features pure-rust,glr,runtime-e2e,ts-compat \
  --test corpus_replay_1071 -- generated::original_bytes_reach_generated_engines_and_documents --exact --nocapture
```

Check the recipe itself with `python3 -m unittest fuzz.test_replay_generated`.
The fixed replay gives local evidence for these cases. It makes no claim
about coverage-guided fuzzing or reusable streaming driver instances.

### Vary the generated parser inputs

Run the [mutation test](../../runtime/tests/generated_mutations_1071.rs)
separately using the same Linux setup. The first command generates cases.
The second replays only the original bytes for `1+2` followed by NUL.

```sh
python3 fuzz/replay_generated.py "$work/campaign" --mutations 1024 --seed 1071
python3 fuzz/replay_generated.py "$work/single" --case 312b3200
```

Use 4 to 2048 cases. The generator mixes valid expressions, invalid
suffixes, arbitrary bytes and edits to the original corpus. Inputs are at
most 16 bytes to bound ambiguous growth. Each runs in a fresh test process
with a two-second deadline and 1 GiB of address space. The full test
phase has 180 seconds. With `pure-rust,glr,runtime-e2e` enabled and
`ADZE_1071_CASE` unset, the mutation test runs only seven smoke inputs.

If a case panics, link the location to the
[no-panic ledgers](../NO_PANIC_POLICY.md#linking-an-executed-panic-to-the-ledgers)
with `cargo run -q -p xtask -- no-panic-classify-log "$work/campaign/replay.log"`.
It fails for a panic in published production code.
These are seeded mutations without coverage feedback or a requested
sanitizer.

For UTF-8, both engines must match a separate check for decimal numbers
and their allowed operators. Each route compares two executions, checks
document invariants and compares typed parsing with extraction. An
overflow can have complete syntax and still require a conversion error at
the original digits. Other bytes take only the byte route.

Keep `replay.log` and `build.jsonl` together. Look for a zero exit,
the observed and distinct counts, separate route outcomes and the final
`complete cases=1024` for the example. If a case fails, take its
`hex=` value from the line before invocation and pass it to `--case`
in a new directory on the same checkout. Use `--case ''` for empty input.
Preserve the original bytes and reduce a reproducible failure to a
regression test with an independent expectation.

The [scheduled lane](../../.github/workflows/generated-replay.yml) runs both
recipes nightly and on manual dispatch, never for a pull request. It uses
the run ID as the seed unless a dispatch supplies one. Download the
`generated-replay-<run id>-<attempt>` artifact and read `receipt.md` for
the seed, source and final lines. The two `replay.log` files hold the
evidence. A missing or different final line does not qualify, and a run
without a finding does not show the absence of defects.

## Check an install receipt

Begin with a clean candidate. Inspect the version and order in the
[release graph](../../policy/release-graph.toml). This command checks the plan.

```sh
cargo run --locked -q -p xtask -- verify-local-release-install --version 0.10.0 --dry-run
```

For registry fixtures that start their own Cargo process, check the
environment inherited by the child. With a warm cache, use `--offline` on
the outer test command and leave `CARGO_NET_OFFLINE` unset. A global
offline setting also blocks the nested install from its loopback registry.

```sh
cargo test --locked --offline -p xtask --bin xtask -- \
  --exact local_registry::provenance::tests::staged_install_matches_cargo_output_and_rechecks_the_retained_image
```

An interrupted run can leave complete-looking files. If the final status
or a required journal is missing, retain those files for diagnosis and
start the candidate again in a fresh directory. Record the two attempts
separately.

For a real local install, use the [native commands and fresh evidence
paths](../release/candidate-receipt-plan-0.10.0.md). Read the command
journals and [qualification code](../../xtask/src/local_release_predicates.rs).
Keep the original evidence intact.

1. **Compare the right sets.** The release graph covers all staged archives.
   Trace the CLI and starter separately from the original packaged lock and
   starter manifest. A starter-only crate need not appear in the CLI build.
   Check roots, versions, active edges, build dependencies, target conditions
   and the exact allowed original-to-served transformation. An unused patch
   record does not prove that Cargo compiled that crate.
2. **Link the commands to the files.** Compare metadata stdout to the saved
   metadata, read compiler artifacts and check the installed executable.
   Check both the working directory and output path for initialization.
   A destination outside the checkout can still inherit the caller's Cargo
   configuration. Inspect the actual starter manifest, lock, source paths
   and runtime output for valid and invalid input.
3. **Read the verdict.** Check each required predicate, its reason and its
   evidence. If the command exits zero with `package_first_qualified` false,
   record that the journey completed without qualification. Preserve any
   disagreement between stored and newly derived results. Run the repaired
   candidate in a fresh directory before making a release claim.

Record platform, candidate and toolchain for each result. Compare the
Linux and Windows receipts on the same candidate. The
[public decision](https://github.com/EffortlessMetrics/adze-swarm/issues/325)
remains separate from local registry work.
