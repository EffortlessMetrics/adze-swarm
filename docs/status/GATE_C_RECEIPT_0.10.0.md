# Gate C receipt — 0.10.0 at origin/main (bounded, audit-only)

> This receipt describes `d2791474` and is kept as a record. For later
> candidates, see the [objective audit](PRODUCT_OBJECTIVE_AUDIT.md).
>
> Executed 2026-11-29 on Windows `x86_64-pc-windows-msvc`, rustc/cargo
> 1.95.0. This is bounded current-main evidence, **not** a Gate C pass:
> C1 stays `stale`, C2 stays `missing` at gate scope (no fixed-runner or
> full local-registry install receipt on this candidate). #1125 Full #853;
> #325 Option B audit-only — no publish, tag, or public mutation.
> Stacking note: PRs #1299–#1310 are unlanded; this lane is based directly
> on `origin/main`, not on those branches.

## Freeze header

| Field | Value |
|---|---|
| Candidate C | `d2791474733d8202fe74e2aee01c6a4903371f20` |
| Tree T | `e56e1dd85e00a906389ca89e68f936fa8064f88d` |
| Cargo.lock SHA256 | `c317afb7ce090516cbb2e72d478d9711a48ef78b60a7b3e0b34a3517465b0a97` |
| Branch | `swarm/gate-c-provenance` (worktree `adze-wt-gate-c`) |

## C1 — release graph / archive / install / binary provenance

| Check | Command | Exit | Result |
|---|---|---|---|
| Release graph | `cargo run -q -p xtask -- check-release-graph` | 0 | 12 crates match ledger order |
| Graph print | `cargo run -q -p xtask -- print-release-graph` | 0 | 12 names (below) |
| Publishable | `./scripts/check-publish.sh` (Git Bash) | 0 | `cargo package --list` + metadata OK, all 12 |
| Publish order | `./scripts/publish-order.sh` | 0 | 12-crate order printed |
| Packet check | `cargo run -q -p xtask -- promotion-packet --source d3c04f57… --public-target 6263c6a8… --version 0.10.0 --check` | 0 | Packet matches generated output; packet itself declares "No receipts attached" |
| Package list | `cargo package -p <crate> --list --locked`, all 12 | 0 ×12 | File counts: bdd 18, type-ops 13, common 10, ir 19, glr 49, linecol 11, macro 55, parsetable 10, tablegen 42, adze 156, tool 61, cli 31; README+LICENSE in every archive |
| Package verify (plain) | `cargo package -p <crate> --locked` | 0 for leaves; 101 for dependents | Expected pre-publish failure: crates.io holds only 0.8.0, co-release 0.10.0 deps unresolved. Not a defect. |
| Package verify (local patches) | `./scripts/package-local-release.sh <crate> --locked`, all 12 | 0 ×10; 101 ×2 | See defect + cycle note below |
| Lock-fixture install proof | `cargo test --locked -p xtask --bin xtask local_registry::provenance::tests::lock_fixture::test_actual_transformed_packaged_lock_prefetch_and_offline_install -- --exact` | 0 | **1 passed / 0 failed / 0 ignored / 215 filtered** (44.25s) |
| Install plan (dry-run) | `cargo run -q -p xtask -- verify-local-release-install --version 0.10.0 --dry-run` | 0 | 12-crate plan; dry-run only, **not** an install claim (#1255) |
| Binary provenance | `cargo build --locked -p adze-cli --bin adze`; `adze --version` | 0 | `adze 0.10.0`; debug binary 13,384,704 B, SHA256 `7cec0d1ad1f28b516a22dabdb07349d6d8d55d3489c7848bdc1401dd38b9fb9f` |

Archive SHA256 (`.crate`, from local-patch packaging; ir/glr archives were
packaged but verify-blocked, see below): adze `6cc4a911…`, bdd `c646f1c5…`,
cli `bc45e665…`, common `7a6908d8…`, type-ops `ae632d34…`, linecol
`d145308e…`, macro `9f6a7fa2…`, parsetable `3356390c…`, tablegen
`25370c0d…`, tool `6ac8f024…` (full hashes in session logs).

### Defect found and fixed in this lane

`scripts/package-local-release.sh` listed only 11 patch entries — it was
missing `adze-common-type-ops-core` (the 12th release-graph crate), so
`adze-common` packaging failed with `no matching package named
'adze-common-type-ops-core' found`. Added
`"adze-common-type-ops-core=crates/common-type-ops-core"`; after the fix
10/12 crates verify-package cleanly.

### Structurally blocked pair (not fixed here)

`adze-ir` and `adze-glr-core` fail tarball verification with
`package collision in the lockfile` under any patch set: they depend on
each other (`ir/Cargo.toml` → `adze-glr-core`, `glr-core/Cargo.toml` →
`adze-ir`, both normal deps), so the packaged copy and the patched
workspace copy collide. Their provenance proof must come from the
`--no-verify` + local-registry path (as in the lock fixture above), not
from `cargo package` verify. Recorded, not relabeled as a pass.

### Windows note

`./scripts/check-publish-stance.sh` reports 27/27 FAIL on Windows
Git Bash (manifest paths mangled by CRLF/backslashes); manifests do
declare `publish = true`. C1 is a Linux gate per the candidate plan —
treat the stance check as Linux-only until the script is ported.

## C2 — perf smoke (hosted/local only, not fixed-runner evidence)

| Check | Command | Exit | Result |
|---|---|---|---|
| Fixture/inventory | `cargo test -p adze-benchmarks --test verify_fixture_parsing verify_benchmark -- --nocapture` | 0 | **2 passed / 0 failed / 0 ignored / 7 filtered** |
| Parse bench compile | `cargo bench -p adze-benchmarks --bench parse_bench --no-run` | 0 | Executable produced |
| Projection bench compile | `cargo bench -p adze-benchmarks --bench document_projection --no-run` | 0 | Executable produced |
| Receipt plan | `cargo run -q -p xtask -- perf-receipt` | 0 | Advisory `product-smoke`, non-blocking |

No throughput numbers are claimed: per candidate plan §5, only the
fixed self-hosted criterion runner produces Gate C perf evidence, and
no such run exists for this candidate. C2 remains `missing`.
