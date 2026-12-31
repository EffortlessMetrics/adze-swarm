# 0.10.0 Promotion Packet

> **This packet does NOT authorize promotion or publication.**
> It is evidence assembly only. Promotion and crates.io publication
> require separate explicit decisions under #325.

Machine-readable twin: `promotion-packet-0.10.0.json` (generated from the same typed packet; do not hand-edit either file).

**Candidate status:** usable-core candidate, #853 not complete

## Identity

| Field | Value |
|---|---|
| Version | 0.10.0 |
| Selected candidate commit | `39e9b14502a347fe54599bb09c7e086a45d47b9f` |
| Selected candidate tree | `e6f39d2998cfe99f68353d01cddbae2ac203d598` |
| Packet commit | `39e9b14502a347fe54599bb09c7e086a45d47b9f` |
| Public target commit | `6263c6a80046d13fb98e3ad319dfe726f32f1010` |
| Public target tree | `565e5ea130a18cb3afcd2bbc03156de228cb8cba` |
| Cargo.lock SHA-256 | `a239291e4c87b35f7c005f713328d97dc20f4c5681466f0ba4bfce4e4f30d847` |
| Roadmap counts | uncomputed |

## Release graph

Publish in this exact order (from `policy/release-graph.toml`):

1. `adze-bdd-governance-core` 0.10.0
2. `adze-common-type-ops-core` 0.10.0
3. `adze-common` 0.10.0
4. `adze-ir` 0.10.0
5. `adze-glr-core` 0.10.0
6. `adze-linecol-core` 0.10.0
7. `adze-macro` 0.10.0
8. `adze-parsetable-metadata` 0.10.0
9. `adze-tablegen` 0.10.0
10. `adze` 0.10.0
11. `adze-tool` 0.10.0
12. `adze-cli` 0.10.0

## Receipts

| Name | Command | Exit code | Executed counts | Source commit | Timestamp (UTC) | Artifact |
|---|---|---|---|---|---|---|
| Supported lane, Linux | `just ci-supported (ci.yml)` | 0 | {"passed":71308,"failed":0,"ignored":17} | `39e9b14502a347fe54599bb09c7e086a45d47b9f` | 2026-12-30T23:12:11Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854089409/job/163618788794 |
| Core tests, Linux | `core-tests.yml` | 0 | {"passed":10908,"failed":0,"ignored":0} | `39e9b14502a347fe54599bb09c7e086a45d47b9f` | 2026-12-30T22:53:59Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854097497/job/163618812326 |
| Packaged install and starter, Linux | `cargo run --locked -q -p xtask -- verify-local-release-install --version 0.10.0 (local-release-receipt.yml, linux)` | 0 | {"passed":3,"failed":0,"ignored":0} | `39e9b14502a347fe54599bb09c7e086a45d47b9f` | 2026-12-30T22:39:57Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854138236/job/163618958253 |
| Package-wide support commands | `xtask package-wide support proof, 30 rows (package-wide-proof.yml)` | 0 | {"passed":12274,"failed":0,"ignored":10} | `39e9b14502a347fe54599bb09c7e086a45d47b9f` | 2026-12-30T23:00:32Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854121414/job/163618896459 |
| Packaged install and starter, Windows | `cargo run --locked -q -p xtask -- verify-local-release-install --version 0.10.0 (local-release-receipt.yml, windows)` | 0 | {"passed":3,"failed":0,"ignored":0} | `39e9b14502a347fe54599bb09c7e086a45d47b9f` | 2026-12-30T22:49:35Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854146723/job/163618988207 |
| Preserved 0.9.0 consumer upgrade, Linux | `preserved_consumer_upgrade (product-proof.yml, lane stable-with-upgrade)` | 0 | {"passed":1,"failed":0,"ignored":0} | `39e9b14502a347fe54599bb09c7e086a45d47b9f` | 2026-12-30T22:47:01Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854129665/job/163619283292 |
| Preserved 0.9.0 consumer upgrade, Windows | `preserved_consumer_upgrade (product-proof.yml, lane stable-with-upgrade)` | 0 | {"passed":1,"failed":0,"ignored":0} | `39e9b14502a347fe54599bb09c7e086a45d47b9f` | 2026-12-30T22:50:50Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854129665/job/163619283272 |
| Workspace tests, Windows | `windows.yml, eight jobs` | 0 | {"passed":69238,"failed":0,"ignored":43} | `39e9b14502a347fe54599bb09c7e086a45d47b9f` | 2026-12-30T23:08:04Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854113707 |

## Explicit non-claims

- This packet does not authorize promotion or publication; #325 still owns authorization.
- #853 is not complete; this packet claims a usable-core candidate only.
- Roadmap/gate counts were not recomputed from the live GitHub issue graph; see roadmap_counts (uncomputed).
- No crates.io publication, tag, or signing is claimed by this packet.
- journey (local-registry package-first install): a receipt is attached, but this packet does not verify full package/install provenance (#1065) or same-candidate Linux and Windows qualification (#880)
- Remote journey links are references only. Their contents and digests were not verified offline.

## Regeneration

Packet commit above records the generation base (HEAD at generation time) as provenance only. `--check` compares all generated fields and files byte-wise except the Packet commit line in this Markdown and the corresponding JSON field; every other difference is a failure.

```bash
cargo run -q -p xtask -- promotion-packet --source 39e9b14502a347fe54599bb09c7e086a45d47b9f --public-target 6263c6a80046d13fb98e3ad319dfe726f32f1010 --version 0.10.0 --output docs/release --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/ci-supported.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/core-tests.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/package-linux.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/package-wide.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/package-windows.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/upgrade-linux.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/upgrade-windows.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/windows.json
cargo run -q -p xtask -- promotion-packet --source 39e9b14502a347fe54599bb09c7e086a45d47b9f --public-target 6263c6a80046d13fb98e3ad319dfe726f32f1010 --version 0.10.0 --check --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/ci-supported.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/core-tests.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/package-linux.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/package-wide.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/package-windows.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/upgrade-linux.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/upgrade-windows.json --receipt docs/release/receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/windows.json
```
