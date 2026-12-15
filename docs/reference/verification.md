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

## Lint and test the code that changed

For a unit-test helper in `runtime/src`, use
`cargo clippy --locked -p adze --all-targets -- -D warnings`.
A library-only lint omits the test build. A named integration test compiles
the library as a dependency, which can also miss the helper.

To reproduce the seven-crate lint from
[the supported script](../../scripts/ci-supported.sh), including its feature
unification, run the following from the repository root.

```sh
cargo clippy -p adze -p adze-macro -p adze-tool -p adze-common \
  -p adze-ir -p adze-glr-core -p adze-tablegen --all-targets -- -D warnings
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
