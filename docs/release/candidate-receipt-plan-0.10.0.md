# 0.10.0 Candidate Receipt Plan (exact, frozen-commit)

> This plan covers all 20 rows of [Full #853](https://github.com/EffortlessMetrics/adze-swarm/issues/853)
> as selected in #1125. Each row needs evidence for one frozen source.
> This document selects no candidate and records no gate result.
> Under #325 Option B the handoff is read-only. Publication, tagging,
> signing and changes to the public repository require a separate decision.

## 1. Freeze (do once, record verbatim)

Start in a clean clone of [adze-swarm](https://github.com/EffortlessMetrics/adze-swarm)
with that repository as `origin`. Use a fresh Bash session (Git Bash on
Windows) and a new worktree for each candidate. Capture the fetched branch
directly so an old remote-tracking ref cannot select the source.

```bash
set -euo pipefail
unset UPDATE_GOLDEN INSTA_FORCE_UPDATE INSTA_FORCE_UPDATE_SNAPSHOTS
export INSTA_UPDATE=no INSTA_FORCE_PASS=0
ref=refs/heads/main   # or the branch of a replacement candidate, see section 7
git fetch --no-tags origin "$ref"
C=$(git rev-parse --verify 'FETCH_HEAD^{commit}')
T=$(git rev-parse --verify "$C^{tree}")
git worktree add --detach "../adze-candidate-$C" "$C"
cd "../adze-candidate-$C"
state=$(git status --porcelain --untracked-files=all)
[[ -z "$state" ]] || { printf '%s\n' "$state" >&2; exit 1; }
printf 'candidate=%s\ntree=%s\n' "$C" "$T"
git rev-parse --verify "$C:policy/release-graph.toml"
git show "$C:Cargo.lock" | sha256sum
rustc -Vv
cargo --version
```

The environment settings put [fixture and snapshot tests](../../book/src/testing.md#running-the-test-suite)
in comparison mode. Apply the PowerShell settings in that guide if you
switch shells.

Check the two tool versions against `rust-toolchain.toml` (1.95.0) and
record the host, release graph blob and lock digest. Hash the committed
lock bytes so checkout line endings cannot change the result. Save logs
outside this worktree. Stop at the first failed command. On Windows, the Bash recipes
call `python3` internally. Make sure that name resolves to Python 3.10 or
newer in Git Bash. For direct PowerShell commands use `python` for the
same interpreter and check `$LASTEXITCODE` after each native command.
After each group check for a clean tree again. Investigate drift on a
separate branch and freeze a new candidate if the source needs a fix.

Include `C, T, OS/arch, rustc, features, command, exit, selected/executed/ignored counts`
with every artifact. Check the names and counts for each intended suite.
A successful command can select zero tests or only ignored tests. Counting
summary lines misses both cases. Retain failures and keep different
commits' results separate.

Platforms: Linux = `ubuntu-latest` (hosted) + fixed runner (§5);
Windows = `windows-2022 / x86_64-pc-windows-msvc / Rust 1.95` only —
no broader platform claim (#1137 contract).

## 2. Gate A — useful candidate and working delivery (7 rows)

| # | Gate row (#853) | Exact command at $C | Platform | Evidence artifact |
|---|---|---|---|---|
| A1 | Cheap H admission, actual G qualification and landing, refusal paths | Trace the PR that produced the selected main revision through §7. Check `Rust Small Result` and `Product Proof Result` against their workflow producers and use the refusal tests in A7. For a replacement candidate, use the runs in §7. | Linux hosted | H, PR test merge, G, M and both result job URLs for each required phase |
| A2 | Nonempty selections and terminal outcomes (#995/#998/#1058) | `cargo test --locked -p xtask --test executed_proof --test proof_receipts --test proof_negative_controls --test support_tier_proof_commands -- --nocapture` then `python3 -B scripts/test_support_tier_qualification.py` | Linux+Win | Separate summaries for all four Rust targets and the Python suite, plus selected labels and executed counts from the proof jobs |
| A3 | Init/build/test and file preservation (#997/#1073/#874) | `just ci-supported` then `cargo test --locked -p adze-cli --test cli_test -- --nocapture` | Linux+Win | Panic ceiling, formatting, strict Clippy, seven core crates, GLR doctests, developer checks and CLI results. The merge group also checks proof receipt targets. |
| A4 | Invalid input, no prefix parse and one-time fallible conversion | `cargo test --locked -p adze --features pure-rust --test typed_ast_contract --test fallible_transforms -- --nocapture` then `cargo test --locked -p adze --features pure-rust,glr --test engine_convergence_dispatch parser_selection_conversion_failure_runs_exactly_once -- --exact --nocapture` | Linux+Win | Both suites and one exact conversion result |
| A5 | Package-first first-hour, no checkout leakage | §4 install journey | Linux+Win | `receipt.json` + `adze-release-evidence` in the per-run temp directory |
| A6 | Ambiguity, projections and independent semantics | `cargo test --locked -p adze-glr-core --test ambiguity_detection_comprehensive test_precedence_resolves_add_mul -- --exact --nocapture` then `just ci-product-plan` and `just ci-product-stable` | Linux | Retain the selected list and the separate execution log with one or more passes per intended test label and nonempty output from the demo binary |
| A7 | Source, version and platform claims | `python3 -B scripts/test_evaluate_required_result.py` then `cargo test --locked -p adze-cli --test readme_quickstart readme_stable_claims_are_in_stable_product_lane -- --exact --nocapture` | Linux | Record the refusal controls and the single README result separately. Reconcile [support tiers](../status/SUPPORT_TIERS.md) against the actual jobs. |

## 3. Gate B — full architecture freeze (7 rows)

| # | Gate row | Exact command at $C | Platform |
|---|---|---|---|
| B1 | One deterministic + one streaming owner, central selection | `cargo test --locked -p adze --lib --tests --bins -- --nocapture` and the owner-specific tests recorded for each issue | Linux+Win |
| B2 | Compiler semantics/identities/normalization/origins/emission | `cargo test --locked -p adze-ir -p adze-common -p adze-glr-core --lib --tests -- --nocapture` | Linux+Win |
| B3 | Canonical flat document, bounded clone/drop and adapters | `cargo test --locked -p adze --features pure-rust,glr,serialization --test adze_document_json -- --nocapture` plus the owners' depth and adapter checks | Linux+Win |
| B4 | Generated/runtime schema, query and ts-compat equivalence | Run the combined projection checks below. Record [advisory golden comparisons](../../book/src/testing.md) separately. | Linux |
| B5 | Grammar, diagnostics, GLR and compatibility boundaries, fallible extraction | `cargo test --locked -p adze-glr-core --features serialization --doc` and both A4 results | Linux+Win |
| B6 | Panic policy, reliability, per-profile API and downstream compatibility | Retain the blocking ceiling in A3 and the individual policy checks below. Check [all six API profiles](../status/api-snapshot/README.md#compare-the-six-profiles) and run the consumer checks below. | Linux |
| B7 | Developer journeys and compiled recipes | `just cookbook` and the executed examples in C5. Run the checkout journey below and compare with the installed CLI in §4. | Linux+Win |

For B4, compile all three targets with the same features. The query test
for trailing whitespace contains assertions that only run with serialization
and ts-compat enabled. Look for
`matrix_trailing_extra_does_not_extend_last_entry_span` and
`parse_document_json_emits_alias_visible_kind_distinct_from_grammar_kind`,
plus the selected-tree comparisons. Check each target's summary.

```bash
cargo test --locked -p adze \
  --features pure-rust,glr,serialization,ts-compat,query,with-grammars \
  --test adze_document_json --test upstream_query_independent_matrix \
  --test ts_compat_selected_tree -- --nocapture
```

For B6, save the blocking panic check from `just ci-supported` and copy
`target/policy/no-panic.md` and `target/policy/no-panic.json` to the evidence
directory before running any advisory checks. The same paths are reused.
The blocking command is
`cargo run -q -p xtask -- check-no-panic-family --mode blocking-ceiling`.
Run each remaining policy command below and retain its exit status and
fresh output. A combined advisory report cannot establish that these
checks passed.

```bash
set -euo pipefail
cargo run --locked -q -p xtask -- check-file-policy --mode blocking-strict
cargo run --locked -q -p xtask -- check-lint-policy --mode blocking-strict
cargo run --locked -q -p xtask -- check-ci-lane-whitelist --mode blocking-strict
cargo run --locked -q -p xtask -- check-doc-artifacts --mode blocking
```

Keep the named API contracts, downstream tests and actual binary run as
three results. With no arguments the demo must return an addition of 1
and the product of 2 and 3.

```bash
set -euo pipefail
cargo test --locked -p adze --test downstream_api_compat --test extract_open_contract --test api_profile_inventory
cargo test --locked -p downstream-demo --lib --test demo_cli -- --nocapture
cargo run --locked -p downstream-demo --quiet
```

For B7 this test scaffolds a project with path dependencies. It exercises
build, test, parse, query and diagnostic output from the checkout. Require
one named pass. Keep this log separate from A5.

```bash
python3 -B scripts/run-required-test.py --label "Checkout first hour" -- \
  cargo test --locked -p adze-cli --test first_hour_journey \
  checkout_first_hour_journey_init_build_test_parse_query_diagnostics -- --exact --nocapture
```

### Tests that need optional features or an explicit start

The merge queue runs the test files listed in
[feature-gated-tests.txt](../../scripts/lib/feature-gated-tests.txt) with
their features, and every example test with and without `glr`. It still skips
single feature-gated tests inside other files, the example tests that
[ci-supported.sh](../../scripts/ci-supported.sh) skips by name with `glr`,
and the opt-in checks below. Run these at `$C` on Linux.

```bash
set -euo pipefail
cargo test --locked -p adze --all-features --no-fail-fast
cargo test --locked --manifest-path example/Cargo.toml --no-fail-fast
python3 -B scripts/run-required-test.py --label "Kept build directory" -- \
  cargo test --locked -p adze-cli --test runner_build_dir_test
python3 -B scripts/run-required-test.py --label "Outside consumer" -- \
  cargo test --locked -p xtask --test api_consumer -- \
  --ignored --exact isolated_generated_consumer
python3 -B scripts/run-required-test.py --label "API change detection" -- \
  cargo test --locked -p xtask --bin xtask -- \
  --ignored --exact release_api::tests::isolated_compiler_mutations
```

In the first log, check that `generated_mutations_1071`, `query_document`,
`query_schema_binding`, `query_validated_refusal`, `query_cursor_captures`,
`upstream_query_differential`, `adze_document_alpha`, `recovery_matrix` and
the `reliability_*` suites each report at least one passed test.

Three workflows take a manual start. Each tests the commit of the ref it is
started from, so check that the run's commit equals `$C`.

| Workflow | Setting | Evidence for |
| --- | --- | --- |
| [Product Proof](../../.github/workflows/product-proof.yml) | lane `stable-with-upgrade` | Upgrade of the preserved 0.9.0 application on Linux and Windows (#1139) |
| [Package-wide support proof](../../.github/workflows/package-wide-proof.yml) | none | All package-wide support commands (#1058) |
| [Generated replay](../../.github/workflows/generated-replay.yml) | none | Seeded and mutated input on generated parsers (#879) |

Any row whose owner issue (#1261/#1267 validator, #1270 journal wiring,
#1187/#1066 custody, #880, #869, #915–#920) is still open at freeze stays
`UNPROVED` in the receipt — command output for a sub-scope must not be
relabeled as gate proof.

## 4. Gate C — freeze handoff (6 rows) + install

| # | Gate row | Exact command at $C | Platform |
|---|---|---|---|
| C1 | Release graph and source/archive/install/binary provenance | `just check-release-graph check-publishable check-publish-stance publish-order` then `cargo run --locked -q -p xtask -- check-package-boundary --mode blocking-strict --release-gate`. Retain the graph, package list, policy and order. Verify provenance separately below. | Linux |
| C2 | Linux/Windows package-first receipts + fixed-runner perf | §4 + §5 | Linux+Win+fixed |
| C3 | CLI protocol, disabled cache and dynamic-loading limits | Follow the native process, output, private framing and cache commands in [product-proof.yml](../../.github/workflows/product-proof.yml) for each platform, including Linux signal and warden checks. Retain the per-target labels and the Windows `--target x86_64-pc-windows-msvc` argument. | Linux+Win |
| C4 | Current-v2 requirements and slice graph, retirement after parity | `bash scripts/spec-system.sh` with Python 3.11+ and the individual checks in B6 plus the named owner checks from #915–#920. Record both findings and outstanding work items. A clean scan alone cannot establish parity. | Linux |
| C5 | Docs, support, known gaps and read-only handoff | Run [`just pre-docs`](../../CONTRIBUTING.md#check-api-documentation). Retain the [book source check](../../CONTRIBUTING.md#check-the-book), both strict Rustdoc builds and three nonempty rows for table generation, runtime and quickstarts. Reconcile [known gaps](../status/KNOWN_RED.md) and support tiers against A7. | Linux |
| C6 | Separate maintainer release decision | No command. Record #325 decision link; absent = packet stays evidence-only | — |

### Native process checks (C3)

These focused reproductions run one suite at a time so an empty target
cannot borrow a passing summary from a different target. Keep the full
workflow checks too, including the generated output and signal assertions.

On Linux, run the following from the checkout root.

```bash
set -euo pipefail
for suite in runner_process_contract runner_linux_signal_contract \
    runner_warden_contract runner_output_contract runner_protocol_contract \
    runner_cache_process_contract
do
  python3 -B scripts/run-required-test.py --label "$suite" -- \
    cargo test --locked -p adze-cli --test "$suite" -- --nocapture --test-threads=1
done
```

On Windows, use a native MSVC toolchain in PowerShell.

```powershell
foreach ($suite in @(
    'runner_windows_process_contract',
    'runner_windows_output_contract',
    'runner_windows_protocol_contract',
    'runner_cache_process_contract'
)) {
    python -B scripts/run-required-test.py --label $suite -- `
        cargo test --locked -p adze-cli --target x86_64-pc-windows-msvc `
        --test $suite -- --nocapture
    if ($LASTEXITCODE -ne 0) { throw "Failed $suite" }
}
```

### Install journey (A5/C1/C2, both OS)

Preview the twelve packages and proposed commands without installing them.

```bash
just verify-local-release-install 0.10.0
```

The recipe invokes `verify-local-release-install --version 0.10.0 --dry-run`.
For the actual isolated registry run, use the hosted workflow below or run
one of the following platform commands. Use a fresh temporary parent
outside the checkout.

On Linux, use Bash.

```bash
set -euo pipefail
evidence_parent=$(mktemp -d /tmp/adze-release.XXXXXXXX) || exit 1
cargo run --locked -q -p xtask -- verify-local-release-install --version 0.10.0 \
  --receipt-out "$evidence_parent/receipt.json" \
  --artifacts-out "$evidence_parent/adze-release-evidence"
```

Run the Linux lock and offline install fixture separately.

```bash
python3 -B scripts/run-required-test.py --label "Cargo lock and offline install assumptions" -- \
  cargo test --locked -p xtask --bin xtask \
  local_registry::provenance::tests::lock_fixture::test_actual_transformed_packaged_lock_prefetch_and_offline_install -- --exact --nocapture
```

On Windows, use PowerShell on a native `x86_64-pc-windows-msvc` toolchain.
The system temp directory must be outside the checkout.

```powershell
$evidenceParent = Join-Path ([System.IO.Path]::GetTempPath()) ("adze-release." + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $evidenceParent -ErrorAction Stop | Out-Null
cargo run --locked -q -p xtask -- verify-local-release-install --version 0.10.0 `
  --receipt-out (Join-Path $evidenceParent "receipt.json") `
  --artifacts-out (Join-Path $evidenceParent "adze-release-evidence")
if ($LASTEXITCODE -ne 0) { throw "Local release install failed" }
```

Run the Windows lock and offline install fixture separately. Both lock
fixtures check Cargo behavior. Neither exercises the full Adze journey.

```powershell
python -B scripts/run-required-test.py --label "Windows Cargo lock and offline install assumptions" `
  -- cargo test --locked -p xtask --target x86_64-pc-windows-msvc --bin xtask `
  local_registry::provenance::tests::lock_fixture::test_actual_transformed_packaged_lock_prefetch_and_offline_install -- --exact --nocapture
if ($LASTEXITCODE -ne 0) { throw "Windows lock fixture failed" }
```

For hosted evidence, run [Local Release Receipt](../../.github/workflows/local-release-receipt.yml)
on the default branch once per platform. Select `linux` and `windows`
in separate dispatches. Enter the same full `candidate_sha` from §1,
set `version` to `0.10.0` and leave `dry_run` off for both. Record the
workflow revision, actual checkout and run attempt. A dry run cannot
supply package evidence (#1255).

Download these artifacts from the same real run and attempt:

| Platform | Artifact | Paths inside the downloaded ZIP |
| --- | --- | --- |
| Linux | `local-release-receipt-0.10.0` | `journey-observations.json` and the remaining evidence at the root |
| Linux | `local-release-receipt-0.10.0-linux-export-<run-id>-<attempt>` | `receipt.json` at the root |
| Windows | `local-release-receipt-0.10.0-windows-<run-id>-<attempt>` | `receipt.json` and `adze-release-evidence/journey-observations.json`, alongside the other files under `adze-release-evidence/` |

Compare `receipt.json` and `journey-observations.json` byte for byte.
Check `source_commit`, version, target, Rust version, crate order and
checksums against §1 and C1. Inspect the installed binary and starter parse.
The [verifier](../../xtask/src/local_release_install.rs) can export a
diagnostic receipt and exit successfully even when qualification is false.
Require `package_first_qualified` at both the top level and inside
`qualification` to be true. Match the seven distinct IDs in
`qualification.predicates` against [REQUIRED](../../xtask/src/local_release_predicates.rs)
and require `derived` to be true for each one. Retain any failed row
and its reason. Missing artifacts, a failed job or an unqualified receipt
leave the platform outstanding. A failure before export can leave the
Linux export artifact absent.

Optionally select `exercise_starter` for both hosts to run the
[extended starter rehearsal](../../scripts/fixtures/package-starter/README.md#exercise-the-exact-cli-from-a-local-registry-run)
on the same installed CLI and original package archives. This requires a
qualified local receipt. It writes a separate `starter-rehearsal-<OS>-<run-id>-<attempt>`
artifact and leaves the registry predicates unchanged. Dry runs skip it.
The artifact also contains the [configuration example](../../scripts/fixtures/package-starter/README.md#try-the-configuration-example)
in `check/rehearsal.json` under `config_dsl`. Compare the typed overflow
failure with the complete syntax document, then verify the four edit phases.
An unchanged parser cannot pass the final `delay` case.

For an advisory timing trial, select `measure_starter` on the same form.
This includes the extended starter and configuration checks even when
`exercise_starter` is unchecked. Dry runs skip both. The selected commit
must contain the [timing helper](../../scripts/fixtures/package-starter/README.md#measure-the-starter-edit-loop).
In the starter artifact, check `timing` in `check/rehearsal.json` against
the command logs under `check/timing-*/` and the edited sources under
`check/timing/calc/`. Hosted machines can vary between runs. Keep this
trial separate from fixed-runner evidence and package qualification.

For the starter's rejected `1 + @`, inspect `commands/00000003/`.
The request uses `cargo run --quiet --example parse -- "1 + @"` to keep Cargo
progress out of stderr. Require a natural exit of 1, empty stdout and exactly
one diagnostic with its source line and caret. The bad token spans
bytes `4..5`. The raw stream ends
in a newline. Only the summary normalizes line endings and omits the last
newline. An earlier receipt that also reports the end of the input comes
from an older parser and cannot prove this check.

Inspect each Cargo request in `intent.json`. The recorded `CARGO_BUILD_BUILD_DIR`
and `CARGO_TARGET_DIR` must point to the same temporary directory for that
request. This keeps intermediate files out of a developer's shared build
directory. The installation uses a fresh target after packaging. The
installed CLI's `init` command does not run Cargo.

Before installation, check the CLI resolution under
`install-lock/commands/00000001/`. The journal records the real native
request, original output bytes and completion for
`cargo --config <local-index> metadata --locked --format-version 1`.
The request uses fresh home and target directories, the extraction of
the served CLI and a five-minute deadline. Require a successful natural
exit and a complete journal. Compare the SHA-256 digests of `intent.json`
and `stdout.bin` with `install-lock/verified.json`, and check that
`install-lock/metadata.json` is the exact stdout used for verification.
The receipt binds both preserved locks to the selected source and version.
Partial captures and failed metadata commands are diagnostic evidence only.

For the installation, inspect `install/verified-build.json` alongside the
preserved `install-lock/metadata.json`, Cargo command journal, tracking record
and `install/compiler-image.bin`. Require the recorded compiler target, locked
package identities and served archive digests to agree. Compare the retained
compiler image digest with the installed image observation. Cargo can move
the reported executable into the install root, so the verifier requires a
unique matching image in the fresh release dependency directory. These file
observations cover the transformed local registry build. They establish
neither immutable execution custody nor installation of the original archives
from crates.io.

Check `starter-resolution/verified.json` against the separate journal for
`cargo metadata --locked --format-version 1` and the saved effective manifest
and lock in `starter-inputs/`. The check runs after the three original starter
commands. The generated project has its own package version and must be the
only workspace member. Its dependency graph must contain the other eleven
0.10.0 release crates from the same local registry, with the served checksums
and unchanged extracted files. The CLI is accounted for by the installation
evidence. This final resolution does not prove that earlier commands used
`--locked` or ran offline.

## 5. Performance (C2, #869 — fixed runner only)

This slice covers repeated generated `adze_example::arithmetic::grammar::parse`
calls, including typed result construction and drop. The historical target name
does not establish GLR conflict coverage. Exclude `fixture_loading_*` (embedded
constants, no file I/O) and `validate_parse_result` (reads a precomputed
`Result::is_ok()`, no traversal).

Before any case runs, require the entire left-associated tree
`1 - (2 * 3) - (4 * 5) - …`, including the order of both factors in every
product, and the expected value. The checks run outside the timed loop.

| Exact Criterion ID | File under `benchmarks/fixtures/arithmetic/` | Bytes | Products | Value |
| --- | --- | ---: | ---: | ---: |
| `arithmetic_parsing/parse/small` | `small.expr` | 244 | 25 | -22749 |
| `arithmetic_parsing/parse/medium` | `medium.expr` | 1096 | 100 | -1363499 |
| `arithmetic_parsing/parse/large` | `large.expr` | 2896 | 250 | -21021249 |

Run this untimed check first at §1's clean checkout. Require exit zero and
exactly the three IDs above, each with `Success`. A filter can select zero
cases and still exit successfully. Retain the oracle output including SHA-256.

```bash
filter='^arithmetic_parsing/parse/(small|medium|large)$'
cargo test --locked --release -p adze-benchmarks --bench glr_performance_real -- --test "$filter"
```

Only for an authorized measurement on one named fixed machine, in the same
shell with the same candidate, toolchain and default features, run the following.
The self-hosted `criterion-smoke` workflow only compiles benchmarks. Neither
its label nor hosted smoke output qualifies a fixed runner.

```bash
: "${C:?Freeze the candidate first}" "${filter:?Run the untimed check first}"
CRITERION_HOME=$(mktemp -d /tmp/adze-perf.XXXXXXXX) || exit 1
export CRITERION_HOME
cargo bench --locked -p adze-benchmarks --bench glr_performance_real -- \
  "$filter" --save-baseline "candidate-$C" &&
cargo bench --locked -p adze-benchmarks --bench glr_performance_real -- \
  "$filter" --baseline "candidate-$C"
```

For each ID under `$CRITERION_HOME`, retain `candidate-$C/` (first run) and
`new/` (replay) with `benchmark.json`, `sample.json`, `estimates.json` and
their hashes. Reject missing cases or empty samples. Keep §1's header for
each command plus runner ID/class, CPU, memory, kernel, Cargo, target,
profile, features, fixture identity, warmup, sample and iteration counts,
median, confidence interval and dispersion. Mark unavailable metrics
`not measured`.

Same-candidate replay measures repeatability only. Regression review requires
a separately identified baseline on the same machine and matching workload,
settings and toolchain. [Policy](../perf/baselines.md) remains advisory.
C2 stays unproved by this slice. #869 still owns fixed-runner evidence for
other fixtures and paths, including documents, projections, queries, diagnostics,
ambiguity, table generation, ABI, and separate cold/warm CLI and build costs.
This workload establishes no stable speed, memory, parity or incremental claim.

Historical context only. The proof-runner-1058 lane reported six
`local_registry` failures in full `cargo test -p xtask` on its untouched base.
Retain that evidence separately from this candidate's scoped commands.

## 6. Packet regeneration (after all receipts, same $C)

Keep the raw evidence from §2–§5. To attach a result, write a JSON object in
the packet's [`Receipt` format](../../xtask/src/promotion_packet.rs). Supply
`name`, the executed `command`, numeric `exit_code`, `executed_counts`
(for example, counts keyed by `passed`, `failed` and `ignored`), the exact
`source_commit` (`$C`), the run's RFC 3339 `timestamp_utc`, and `artifact`.
Use `"kind": "journey"` when attaching a package journey. The raw
`receipt.json` from §4 is the artifact behind that packet entry.
Record actual counts. An accepted test receipt has
exit code zero, at least one executed test and zero failures. Use a positive
integer or an object of nonnegative integer counts. A successful run has
equal `passed` and `executed` counts when both are present. The optional
`selected` count equals `executed` plus `ignored`. A supplied `total`
also includes any `ignored`, `skipped`, `filtered_out` and `measured` cases.
Keep durations and other metadata in the artifact.

`artifact` identifies the underlying evidence, such as a ci-supported log or
the install verifier's §4 JSON. Use a tracked checkout-relative artifact path
or a durable CI run/job URL. Stage the final, nonempty evidence file before
generation. The packet records the SHA-256 of its Git blob. If the receipt
supplies `artifact_sha256`, it must agree. The tool validates the structure
of remote artifact links offline and preserves supplied digests.
The reviewer must check the linked run and its contents. Packet generation
and check mode may fetch missing commits from the swarm or public
repository.

For a local `journey`, give each native run its own directory. Point
`artifact` at its `receipt.json`. Use the three generated starter tests
as the executed count. Stage these small files beside the export, preserving
their exact bytes and paths from §4. For example, in a separate packet
checkout with `$run` pointing at a trusted local run and `$C` set to
the tested commit, prepare the Linux entry as follows.

```bash
set -euo pipefail
dest="docs/release/receipts/$C/linux"
mkdir -p "$(dirname "$dest")"
mkdir "$dest"
cp "$run/receipt.json" "$dest/"
for report in archive-provenance.json qualification.json install/verified-build.json \
    install-lock/verified.json starter-resolution/verified.json \
    commands/00000001/stdout.bin \
    commands/00000002/stdout.bin commands/00000003/stderr.bin; do
  file="adze-release-evidence/$report"
  mkdir -p "$dest/$(dirname "$file")"
  cp "$run/$file" "$dest/$file"
done
git -c core.autocrlf=false add -- "$dest"
```

Use a separate `windows` directory for the matching Windows run. Review
the staged paths before committing. Keep the full native archives,
executables and journals with their original evidence. Only the three
listed text streams from the starter belong in this compact copy.

Generation and `--check` both compare the source commit and tree, graph
order, qualification, build host, installer locks, package checksums and
starter results. Every archived package needs a successful metadata check.
The compiler report must account for at least one unit per compiled release
package. The lock, compiler report and starter must identify the same
verified loopback index. The compiler root must name the CLI crate, version
and binary target. Cargo tracking and the observed install path must agree
on the binary name for the reported host, even when checking the packet
on a different OS. The recorded dependency image must belong to the same
release directory and match the CLI name, metadata hash format and host
extension. The compiler release must match the native installation
requirement. Each checksum map must contain each package name only once.
The CLI build can use a subset of the packages. The
starter must resolve all the served packages except the CLI, using its
own retained manifest and lock. Use the reader built from the selected
source. It checks the starter arguments and retained output against that
version’s native plan before comparing the exported summaries. A summary
may omit Cargo progress and cannot replace the retained parser output.

Both packet formats show the reported digests. The packet reads the
staged files in place and never follows temporary paths from the
receipt. A partial export, missing companion or unstaged edit fails.
Keep older, unqualified runs as historical evidence. Treat remote links
as references requiring a separate audit.
This check cannot rederive the full native run or certify custody of an
executable.

The file passed to `--receipt` is the packet
receipt itself. Commit it alongside the packet under
`docs/release/receipts/<source-commit>/` so a fresh checkout can read it.
Use paths without spaces or shell metacharacters because the generator prints
each argument verbatim in the regeneration commands.

Prepare the packet in a separate worktree based on `$C` so the
candidate worktree stays clean. From the packet worktree root, list each
real receipt once in order. In this Bash example the typed extraction
receipt is already present. Supply `P` as the full public commit reviewed
for this handoff. Compare it to the public default branch read-only and
review any drift before continuing. A failed graph check requires a source
fix and a new freeze. Never regenerate that graph to make the check pass.

```bash
set -euo pipefail
: "${C:?Set the frozen source commit from section 1}"
: "${P:?Set the reviewed public commit for this handoff}"
head=$(git rev-parse --verify HEAD)
[[ "$head" == "$C" ]] || { echo "Packet worktree must start at C" >&2; exit 1; }
public_tip=$(git ls-remote --exit-code https://github.com/EffortlessMetrics/adze.git HEAD | cut -f1)
[[ "$P" =~ ^[0-9a-f]{40}$ && "$P" == "$public_tip" ]] || { echo "Review public drift" >&2; exit 1; }
just check-release-graph
receipt_args=(--receipt "docs/release/receipts/$C/typed-extraction.json")
cargo run --locked -q -p xtask -- promotion-packet --source "$C" \
  --public-target "$P" --version 0.10.0 --output docs/release "${receipt_args[@]}"
cargo run --locked -q -p xtask -- promotion-packet --source "$C" \
  --public-target "$P" --version 0.10.0 --check "${receipt_args[@]}"
git status --short -- docs/release/
```

A packet with no receipts attached cannot satisfy C1/C2. A successful
`--check` confirms that the two files match regeneration. Empty and partial
packets retain the incomplete status and uncomputed counts.

## 7. Landing sequence (parent executes, #1028)

For each source PR, review the exact head `H` after focused tests.
Record the separate PR test merge and cheap admission results. A changed
head, revoked authorization or a new finding invalidates eligibility.
After conditional authorization and admission, check the actual merge
group `G` once and read back the protected main commit `M` and its tree.
Preserve the identities and membership even if some hashes coincide.

Freeze the selected main commit as `C` in §1. A PR adding the later
packet and receipts has its own head, checks and landing. Its source field
still identifies `C`. Keep protections and required checks intact.
#325 remains a separate decision.

### A replacement candidate after main has moved on

If a blocker turns up while `main` already holds other changes, build the
next candidate from the previous one plus only the fixes:

1. Land each fix on `main` first, through its own PR and the queue.
2. Create a branch at the previous candidate and add the fixes with
   `git cherry-pick -x`. Put their changelog lines under 0.10.0.
3. Compare the branch with the previous candidate. The difference must be
   the fixes and nothing else.
4. Freeze the branch tip as `C`, with `ref` in §1 set to that branch.
5. Repeat every row. Results of the previous candidate don't count.

Start the hosted workflows from the branch, because they test the ref they
start from. `local-release-receipt.yml` also needs `candidate_sha`. The branch
never passes the merge queue, so for A1 start `em-ci-routed-rust.yml` and
`product-proof.yml` on it and record `Rust Small Result` and
`Product Proof Result` from those runs. Record the queue runs of the fixes as
well. Also start `ci-policy.yml`, which otherwise runs when `main` changes.

Two checks run only in a queue. Run them at `C`, with the previous candidate
as the base:

```bash
set -euo pipefail
base=PREVIOUS_CANDIDATE_SHA
event=$(mktemp)
printf '{"merge_group":{"base_sha":"%s","head_sha":"%s"}}' "$base" "$C" >"$event"
GITHUB_EVENT_PATH=$event bash scripts/check-proof-receipt-targets.sh
BASE_SHA=$base EXPECTED_HEAD=$C bash scripts/check-config-edit-journey.sh
```

Don't move or delete the branch before the release is published. No other ref
holds the commit.

## 8. Focused proof for this docs slice

Check the preflight, receipt validation and packet failure paths from the
checkout root. Keep a separate nonempty summary for each target.

```bash
set -euo pipefail
cargo test --locked -p xtask --test release_preflight -- --nocapture
cargo test --locked -p xtask --test promotion_packet -- --nocapture
cargo test --locked -p xtask --bin xtask promotion_packet:: -- --nocapture
```

Then run the `--check` command in the committed packet's
[Regeneration section](promotion-packet-0.10.0.md#regeneration). It includes
the swarm source, public target and any receipt arguments used for that packet.
The check rereads those receipts. Both saved files must record the same
nonzero 40-digit hexadecimal packet commit. Only that field may differ
from regeneration. Everything else must match byte for byte, including
line endings and any similar wording inside a receipt.

```bash
./scripts/fmt-workspace.sh --check   # docs-only: expect no Rust fmt delta
```
