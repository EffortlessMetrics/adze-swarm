# 0.10.0 Candidate Receipt Plan (exact, frozen-commit)

> Docs slice only. This plan does **not** select a candidate, authorize
> promotion/publication, or claim any gate passes. #1125 = Full #853;
> #325 Option B = audit-only (no public mutation/publish). All 20
> Gate A/B/C checkboxes in #853 are unproved at gate scope until executed
> on the frozen candidate below (see gate-evidence-map lane).

## 1. Freeze (do once, record verbatim)

```bash
# Linux bash / Windows Git-Bash or PowerShell equivalent for git lines
git fetch origin
C=$(git rev-parse origin/main)          # freeze candidate; example at plan authoring: d2791474733d8202fe74e2aee01c6a4903371f20
T=$(git rev-parse "$C^{tree}")          # example: e56e1dd85e00a906389ca89e68f936fa8064f88d
git worktree add --detach ../adze-candidate-$C $C
cd ../adze-candidate-$C
git status --porcelain                  # must be empty
rustc --version; cargo --version        # must be 1.95.0 (rust-toolchain.toml)
sha256sum Cargo.lock                    # Windows: (Get-FileHash Cargo.lock -Algorithm SHA256).Hash.ToLower()
```

Receipt header for every artifact: `C, T, OS/arch, rustc, command, exit,
selected/executed/ignored counts`. Zero selected, ignored-only, or a count
of `test result:` lines is not proof (AGENTS.md). Retain failures; do not
re-run a gate on a different commit and merge receipts.

Platforms: Linux = `ubuntu-latest` (hosted) + fixed runner (§5);
Windows = `windows-2022 / x86_64-pc-windows-msvc / Rust 1.95` only —
no broader platform claim (#1137 contract).

## 2. Gate A — useful candidate and working delivery (7 rows)

| # | Gate row (#853) | Exact command at $C | Platform | Evidence artifact |
|---|---|---|---|---|
| A1 | Cheap H admission + actual-G qualification/landing, negative/refusal | PR on $C: required contexts `Rust Small Result`, `Product Proof Result`; `python3 scripts/evaluate-required-result.py` (via workflows) | Linux hosted | H/G/M SHAs + both result job IDs/URLs in PR landing comment |
| A2 | Selected proof nonzero, terminal outcomes (#995/#998/#1058) | `cargo test --locked -p xtask --test executed_proof --test support_tier_proof_commands -- --nocapture` then `python3 scripts/test_support_tier_qualification.py` | Linux+Win | `run-required-test.py` labels with passed>0 |
| A3 | Ordinary init/build/test, file preservation (#997/#1073/#874) | `just ci-supported` (=`./scripts/ci-supported.sh`); `cargo test --locked -p adze-cli --test cli_test -- --nocapture` | Linux+Win | ci-supported log: fmt+clippy `-D warnings`+7-crate tests+GLR doctests |
| A4 | Invalid input, no prefix parse, one-time fallible conversion | `cargo test --locked -p adze --features pure-rust --test typed_ast_contract -- --nocapture` | Linux+Win | exact-test names/counts |
| A5 | Package-first first-hour, no checkout leakage | §4 install journey | Linux+Win | `receipt.json` + `adze-release-evidence` in the per-run temp directory |
| A6 | Ambiguity/projection rows, independent semantics | `cargo test --locked -p adze-glr-core --test ambiguity_detection_comprehensive test_precedence_resolves_add_mul -- --exact --nocapture` + stable canaries `scripts/ci-product-stable.sh` | Linux | ci-product-stable log (dry-run first: `--dry-run`) |
| A7 | Source/version/platform receipts support advertised claims | `python3 scripts/test_evaluate_required_result.py; cargo test --locked -p adze-cli readme_stable_claims_are_in_stable_product_lane -- --exact --nocapture` | Linux | SUPPORT_TIERS.md row↔command mapping, no stale rows |

## 3. Gate B — full architecture freeze (7 rows)

| # | Gate row | Exact command at $C | Platform |
|---|---|---|---|
| B1 | One deterministic + one streaming owner, central selection | `cargo test --locked -p adze --lib --tests --bins -- --nocapture` (in ci-supported) + owner-named focused tests recorded per owner issue | Linux+Win |
| B2 | Compiler semantics/identities/normalization/origins/emission | `cargo test --locked -p adze-ir -p adze-common -p adze-glr-core --lib --tests -- --nocapture` | Linux+Win |
| B3 | One canonical flat document, bounded clone/drop, adapters | `cargo test --locked -p adze --features "pure-rust,serialization,glr" --test adze_document_json -- --nocapture` | Linux+Win |
| B4 | Canonical generated/runtime schema, one query impl, ts-compat equivalence | `cargo test --locked -p adze --features "pure-rust,serialization" --test adze_document_json -- --nocapture`; golden: `./scripts/ci-product.sh --dry-run` then advisory run | Linux |
| B5 | Grammar/diagnostics/GLR/compat boundaries, fallible extraction | `cargo test --locked -p adze-glr-core --features serialization --doc`; `cargo test --locked -p adze --features pure-rust --test typed_ast_contract -- --nocapture` | Linux+Win |
| B6 | No-panic scope, reliability, per-profile API, downstream compat | `cargo run -q -p xtask -- policy-report`; `cargo run -q -p xtask -- check-no-panic-family --mode advisory`; `cargo test --locked -p downstream-demo -- --nocapture; cargo run -p downstream-demo --quiet` | Linux |
| B7 | Developer journeys + compiled recipes | `cargo test --locked -p adze-cli -- readme_arithmetic_quickstart_builds_and_runs getting_started_quickstart_builds_parses_and_reports_diagnostics book_quickstart_builds_parses_and_reports_diagnostics --exact --nocapture` (exact names as in SUPPORT_TIERS) | Linux+Win |

Any row whose owner issue (#1261/#1267 validator, #1270 journal wiring,
#1187/#1066 custody, #880, #869, #915–#920) is still open at freeze stays
`UNPROVED` in the receipt — command output for a sub-scope must not be
relabeled as gate proof.

## 4. Gate C — freeze handoff (6 rows) + install

| # | Gate row | Exact command at $C | Platform |
|---|---|---|---|
| C1 | Release graph + source/archive/install/binary provenance | `just check-release-graph; just check-publishable; just check-publish-stance; just publish-order` | Linux |
| C2 | Linux/Windows package-first receipts + fixed-runner perf | §4 + §5 | Linux+Win+fixed |
| C3 | Honest CLI protocol/cache, bounded dynamic-loading claim | `cargo test --locked -p adze-cli --target x86_64-pc-windows-msvc --test runner_windows_process_contract --test runner_windows_output_contract --test runner_windows_protocol_contract -- --nocapture` (Win); Linux equivalents in product-proof.yml stable lane | Linux+Win |
| C4 | Current-v2 requirements/slice graph, retire obsolete after parity | `cargo run -q -p xtask -- policy-report` + governance owner checks from #915–#920 (named in receipt; not inferred) | Linux |
| C5 | Docs/support/known-gap reconciliation, read-only public handoff | Run [`just pre-docs`](../../CONTRIBUTING.md#check-api-documentation) and retain the strict Rustdoc output and all three executed test rows. Reconcile `docs/status/KNOWN_RED.md` and `docs/status/SUPPORT_TIERS.md` against A7. | Linux |
| C6 | Separate maintainer release decision | No command. Record #325 decision link; absent = packet stays evidence-only | — |

### Install journey (A5/C1/C2, both OS)

```bash
# plan only (nonzero-safe, no registry mutation):
cargo run -q -p xtask -- verify-local-release-install --version 0.10.0 --dry-run
just verify-local-release-install 0.10.0
# actual isolated local-registry receipt (hosted workflow_dispatch: .github/workflows/local-release-receipt.yml):
# Use a temporary parent outside this checkout; /tmp is the Unix example.
evidence_parent=$(mktemp -d /tmp/adze-release.XXXXXXXX) || exit 1
cargo run -q -p xtask -- verify-local-release-install --version 0.10.0 \
  --receipt-out "$evidence_parent/receipt.json" \
  --artifacts-out "$evidence_parent/adze-release-evidence"
# actual Cargo-lock fixture already wired in product-proof:
python3 scripts/run-required-test.py --label "Cargo lock and offline install assumptions" -- \
  cargo test --locked -p xtask --bin xtask \
  local_registry::provenance::tests::lock_fixture::test_actual_transformed_packaged_lock_prefetch_and_offline_install -- --exact --nocapture
```

On Windows, use PowerShell on a native `x86_64-pc-windows-msvc` toolchain.
The system temp directory must be outside the checkout.

```powershell
$evidenceParent = Join-Path ([System.IO.Path]::GetTempPath()) ("adze-release." + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $evidenceParent -ErrorAction Stop | Out-Null
cargo run -q -p xtask -- verify-local-release-install --version 0.10.0 `
  --receipt-out (Join-Path $evidenceParent "receipt.json") `
  --artifacts-out (Join-Path $evidenceParent "adze-release-evidence")
```

Run the Windows lock-assumption fixture separately. It checks Cargo's lock
and offline install behavior, not the full Adze package journey:

```powershell
python scripts/run-required-test.py --label "Windows Cargo lock and offline install assumptions" `
  -- cargo test --locked -p xtask --target x86_64-pc-windows-msvc --bin xtask `
  local_registry::provenance::tests::lock_fixture::test_actual_transformed_packaged_lock_prefetch_and_offline_install -- --exact --nocapture
```

Use a new temp parent for each execution so both output paths are new and
earlier results stay intact. Success requires the receipt JSON, installed
binary identity, and a successful starter parse. A dry run does not
exercise installation (#1255).

For a hosted run, select **Local Release Receipt** in Actions. The workflow
must exist on the default branch. The selected dispatch branch supplies the
workflow definition and must include the platform selector. Choose `windows`,
enter the full reviewed commit ID in `candidate_sha`, and select version
`0.10.0`. Linux is the default and uses the dispatch commit when this field
is empty. Supply the same `candidate_sha` for both platform receipts. The log
records the workflow revision and the actual candidate checkout separately.

Download these artifacts from the same real run and attempt:

| Platform | Artifact | Paths inside the downloaded ZIP |
| --- | --- | --- |
| Linux | `local-release-receipt-0.10.0` | `journey-observations.json` and the remaining evidence at the root |
| Linux | `local-release-receipt-0.10.0-linux-export-<run-id>-<attempt>` | `receipt.json` at the root |
| Windows | `local-release-receipt-0.10.0-windows-<run-id>-<attempt>` | `receipt.json` and `adze-release-evidence/journey-observations.json`, alongside the other files under `adze-release-evidence/` |

On success, the exported receipt and retained journey observation match byte for
byte. Inspect the qualification fields in that receipt. On failure, inspect the
job log and any files the harness wrote. A failure before export leaves the
Linux export artifact absent. A dry run prints the plan and produces no receipt
artifact.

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
`kind` is optional. Record the actual counts. An accepted test receipt has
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
supplies `artifact_sha256`, it must agree. The offline check validates the
structure of remote links and preserves supplied digests. The reviewer
must check the linked run and its contents.

The file passed to `--receipt` is the packet
receipt itself. Commit it alongside the packet under
`docs/release/receipts/<source-commit>/` so a fresh checkout can read it.
Use paths without spaces or shell metacharacters because the generator prints
each argument verbatim in the regeneration commands.

From the checkout root, list the actual receipt paths once, in order. This
Bash example assumes a receipt for the typed extraction test.

```bash
receipt_args=(--receipt "docs/release/receipts/$C/typed-extraction.json")
cargo run -q -p xtask -- generate-release-graph
just check-release-graph
cargo run -q -p xtask -- promotion-packet --source $C \
  --public-target 6263c6a80046d13fb98e3ad319dfe726f32f1010 \
  --version 0.10.0 --output docs/release "${receipt_args[@]}"
cargo run -q -p xtask -- promotion-packet --source $C \
  --public-target 6263c6a80046d13fb98e3ad319dfe726f32f1010 \
  --version 0.10.0 --check "${receipt_args[@]}"
git status --short -- docs/release/
```

A packet with no receipts attached cannot satisfy C1/C2. A successful
`--check` confirms that the two files match regeneration. Empty and partial
packets retain the incomplete status and uncomputed counts.

## 7. Landing sequence (parent executes, #1028)

`focused proof (§2–§6) → review/repair → exact H=$C → conditional landing
authorization → cheap admission (Rust Small/Product Proof Result) →
actual G qualified once → protected M → cheap acceptance readback`.
H, test-merge subject, G, M are distinct identities; changed head or new
finding invalidates eligibility. No synthetic statuses, no protection
relaxation, no public promotion/tag/publish in this plan (#325 audit-only).

## 8. Focused proof for this docs slice

From the checkout root, run the `--check` command in the committed packet's
[Regeneration section](promotion-packet-0.10.0.md#regeneration). It includes
the swarm source, public target and any receipt arguments used for that packet.
The check rereads those receipt files and compares the regenerated Markdown
and JSON as text. It normalizes CRLF/LF line endings and masks lines
containing the packet-generation commit marker before comparison.

```bash
./scripts/fmt-workspace.sh --check   # docs-only: expect no Rust fmt delta
```
