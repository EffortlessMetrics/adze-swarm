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
| Selected candidate commit | `9ee0c2d88cba2488b2c358504a1f471d91cabb0c` |
| Selected candidate tree | `ddcd90598c1e17d32f9f434e05abb035b160e568` |
| Packet commit | `9ee0c2d88cba2488b2c358504a1f471d91cabb0c` |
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
| Supported lane, Linux | `just ci-supported (ci.yml)` | 0 | {"passed":71307,"failed":0,"ignored":17} | `9ee0c2d88cba2488b2c358504a1f471d91cabb0c` | 2026-12-30T17:52:25Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798883962/job/163430934861 |
| Core tests, Linux | `core-tests.yml` | 0 | {"passed":10907,"failed":0,"ignored":0} | `9ee0c2d88cba2488b2c358504a1f471d91cabb0c` | 2026-12-30T17:27:53Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798893967/job/163430965048 |
| Packaged install and starter, Linux | `cargo run --locked -q -p xtask -- verify-local-release-install --version 0.10.0 (local-release-receipt.yml, linux)` | 0 | {"passed":3,"failed":0,"ignored":0} | `9ee0c2d88cba2488b2c358504a1f471d91cabb0c` | 2026-12-30T17:13:45Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798943050/job/163431138388 |
| Package-wide support commands | `xtask package-wide support proof, 30 rows (package-wide-proof.yml)` | 0 | {"passed":12274,"failed":0,"ignored":10} | `9ee0c2d88cba2488b2c358504a1f471d91cabb0c` | 2026-12-30T17:24:33Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798921737/job/163431064307 |
| Packaged install and starter, Windows | `cargo run --locked -q -p xtask -- verify-local-release-install --version 0.10.0 (local-release-receipt.yml, windows)` | 0 | {"passed":3,"failed":0,"ignored":0} | `9ee0c2d88cba2488b2c358504a1f471d91cabb0c` | 2026-12-30T17:21:50Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798954064/job/163431171420 |
| Preserved 0.9.0 consumer upgrade, Linux | `preserved_consumer_upgrade (product-proof.yml, lane stable-with-upgrade)` | 0 | {"passed":1,"failed":0,"ignored":0} | `9ee0c2d88cba2488b2c358504a1f471d91cabb0c` | 2026-12-30T17:24:27Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798933439/job/163431471000 |
| Preserved 0.9.0 consumer upgrade, Windows | `preserved_consumer_upgrade (product-proof.yml, lane stable-with-upgrade)` | 0 | {"passed":1,"failed":0,"ignored":0} | `9ee0c2d88cba2488b2c358504a1f471d91cabb0c` | 2026-12-30T17:21:49Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798933439/job/163431470914 |
| Workspace tests, Windows | `windows.yml, eight jobs` | 0 | {"passed":69237,"failed":0,"ignored":43} | `9ee0c2d88cba2488b2c358504a1f471d91cabb0c` | 2026-12-30T17:50:57Z | https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798913733 |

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
cargo run -q -p xtask -- promotion-packet --source 9ee0c2d88cba2488b2c358504a1f471d91cabb0c --public-target 6263c6a80046d13fb98e3ad319dfe726f32f1010 --version 0.10.0 --output docs/release --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/ci-supported.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/core-tests.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/package-linux.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/package-wide.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/package-windows.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/upgrade-linux.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/upgrade-windows.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/windows.json
cargo run -q -p xtask -- promotion-packet --source 9ee0c2d88cba2488b2c358504a1f471d91cabb0c --public-target 6263c6a80046d13fb98e3ad319dfe726f32f1010 --version 0.10.0 --check --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/ci-supported.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/core-tests.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/package-linux.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/package-wide.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/package-windows.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/upgrade-linux.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/upgrade-windows.json --receipt docs/release/receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/windows.json
```
