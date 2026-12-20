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
2. The installed CLI created `starter λ/calc`. Cargo resolved its version-only
   dependencies from the directory source. The script checks the selected
   library paths and checksums against the consumer lockfile.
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
   Subtraction first fails, then parses after an edit. A missing operand type
   must break the build with exit 101 and the expected diagnostic. The repair
   accepts both `-` and a new `~` alias, catching a stale generated parser.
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
