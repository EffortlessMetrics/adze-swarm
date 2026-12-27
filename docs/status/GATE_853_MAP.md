# #853 Gate A/B/C Evidence Map

> This map describes `main` on 2026-11-29 and is kept as a record. Issue
> states and evidence have changed since. For the current status, see the
> [objective audit](PRODUCT_OBJECTIVE_AUDIT.md) and [#853](https://github.com/EffortlessMetrics/adze-swarm/issues/853).

**Audited:** 2026-11-29 against `origin/main` `d2791474733d8202fe74e2aee01c6a4903371f20`
(packet commit `d3c04f57`, see `docs/release/promotion-packet-0.10.0.md`).
**Authority:** #853 checkboxes (all unchecked at audit), #1137 resume checkpoint
2026-11-04 (verified main then `1af55bb3`), #1125 (Full #853 selected, no bounded
preview), #325 Option B audit-only (no public mutation/publish).
**Status key:** `proved` = gate-scope receipt on an accepted candidate;
`stale` = bounded receipt exists but predates current main or covers only a
sub-slice; `missing` = no gate-scope executed receipt. No checkbox is `proved`
at gate scope without a gate-scope executed receipt on an accepted candidate,
regardless of owner issue state — bounded sub-proofs are named, not promoted.

| Gate | Checkbox (#853) | Owner issue(s) | Source symbol / test | Last executed receipt (commit + cmd + counts) | Status |
|---|---|---|---|---|---|
| A1 | Honest cheap current-H admission + actual-G qualification/landing, Ready transition, negative/refusal | #1025/#1026/#1027/#1028, #1166(done per #853) | `.github/workflows/*`; required contexts `Rust Small Result`, `Product Proof Result` | #1264: G=M `1af55bb3` Rust 126354457634 / Product 126350364275 pass (2026-11-04 #1137). Post-`1af55bb3` landings #1284–#1298 not re-mapped in #1137 | stale |
| A2 | Selected proof executes intended nonzero work, preserves terminal outcomes | #995/#998/#1058, #1267/#1261 | `xtask` executed-proof runner; #1261 validator (15 methods authored) | #1261 G `a894c72c` Supported 126356641144 running, Product no-work at #1137 checkpoint; exact-15 result not reconciled there. Quarantined 5 rows per review 6614512861 | missing |
| A3 | Ordinary init/build/test + target-context/file-preservation | #997/#1073/#874; done #1076/#1077/#1079/#1080 | `adze-cli` `test_init_*`; `cargo test -p adze-cli test_init_generates_buildable_project` | Bounded CLI tests in `docs/status/PRODUCT_PROOF_MAP.md` (2026-07-25, pre-0.10 candidate); no current-candidate receipt in #1137 | stale |
| A4 | Real invalid-input outcomes, no prefix parse, one-time fallible conversion, no extraction after syntax failure | #864, #859, parser owners #858/#897 | `runtime/src/parser_v4.rs:378 parse_document`; `runtime/src/document.rs:90 AdzeDocument`; `generated_parse_errors` tests | `PRODUCT_PROOF_MAP.md` Stabilizing rows (bad-input no-panic) at PR #741 head `d8d24b34`, Product run 27025600278 (2026-06-05) — not current candidate | stale |
| A5 | Full package-first first-hour journey without checkout leakage | #880/#874/#1065, #1270 | `xtask/src/local_registry_starter.rs:104 ReleaseCommand::new`, `:177 capture` | #1264 tiny 2-crate fixture only: 19 cmds/platform, 3 Cargo-101 negatives, byte-equal install (G=M `1af55bb3`) — explicitly not full installed Adze per #1137 | missing |
| A6 | Selected ambiguity/projection rows + ordinary generated values, independent semantic assertions | #861/#1031/#1187/#1061 | `projection_equivalence` tests; `xtask/src/local_registry*` physical baseline #1258 | #1258 landed G=M `e662e83f` Rust 126241510772/Product 126224889766; #1257 generated 263/264/1000-assignment + 12,000-token controls (#853 18:59 checkpoint). Wider rows open | stale |
| A7 | Source/version/platform receipts support every advertised-core claim | #873/#881, #1065 | `docs/status/SUPPORT_TIERS.md` (2026-11-03); `promotion-packet-0.10.0.*` at `d3c04f57` | Packet at `d3c04f57`: "No receipts attached", roadmap counts uncomputed — self-declared non-proof | missing |
| B1 | One deterministic + one streaming owner, central selection, native failure authority | #858/#895/#896/#897 | `runtime/src/parser_v4.rs`; GLR core; no cross-engine fallback (#897 open) | Bounded: #1252/#1251 streaming EOF accepted G=M `e56318c9` (App15368 pass, #853). Engine convergence not closed | stale |
| B2 | Safe admitted compiler semantics, identities, normalization, positional origins, emission | #862/#979/#985/#1059/#1060/#981/#1187 | `adze-ir` builders (#985 typed capacity errors, 253 tests at H `1b2535e0` per #853) | #985 Ready #1207 receipt is PR-head, pre-landing in cited checkpoint; #1258 physical origins landed `e662e83f`, occurrence V2/V3 open | stale |
| B3 | One canonical flat document; bounded construction/traversal/clone/drop; explicit temporary adapters | #859/#899/#901/#1068; done #860/#900 | `runtime/src/document.rs:90 AdzeDocument`; `runtime/src/__private.rs:619 parse_document` | `adze_document_alpha` / `typed_ast_contract_parse_document_ast_matches_parse` in proof map (2026-07-25); no current-candidate bounded clone/drop receipt | stale |
| B4 | One canonical generated/runtime schema; one semantic query; document-backed ts-compat; complete selected equivalence | #863/#1061/#1165, #861/#1069/#870, ts-compat #1068 | `adze-tablegen` schema gen; `query_differential`, `ts_compat_selected_tree` tests | Proof-map Stabilizing rows at `66c2d894` (#964/#966); #1181 Draft H `10bda320` strict/legacy 13, transport 9/10 — not landed at checkpoint | stale |
| B5 | Useful grammar, diagnostics, GLR, compatibility boundaries; fallible extraction | #876/#1062/#864, #877/#1030 | `typed_ast_contract` tests; `cargo test -p adze --features pure-rust --test typed_ast_contract typed_ast_contract_left_associative_addition -- --exact` | Fresh local: main `d2791474`, rustc 1.95.0, **1 passed / 0 failed / 0 ignored** (4 filtered) 2026-11-29 in this audit — single row only, not gate scope | stale |
| B6 | Scoped no-panic control, bounded reliability, per-profile API, downstream compatibility | #867/#879/#1071, #871/#1072 | `runtime/src/__private.rs` parse_document family; downstream starter `testing/downstream-starter` | #1207/#985 253 tests PR-head only; no landed per-profile API inventory receipt (#1072 open) | missing |
| B7 | Working developer journeys + compiled recipes | #874/#1129/#1130/#1131/#1138/#1140/#882 | `adze-cli` getting-started tests; `testing/downstream-starter` | #1132 sample contract 9 + anchor 1 + edit/break/repair 1 (54.61s) at H `817ffd68`, Linux source-path only per #853 — Windows/installed/human journey open | stale |
| C1 | Exact release graph + source/archive/install/binary provenance | #1064/#1065/#881 | `policy/release-graph.toml` (12 rows); `xtask -- promotion-packet` | #1260 provenance landed G=M `39ee7416` Rust 126145201156/Product 126135154416, Supported 60,229/0/70; packet `d3c04f57` lists graph but no receipts | stale |
| C2 | Current selected Linux/Windows package-first receipts + fixed-runner performance | #880/#869 | `xtask/src/local_registry_starter.rs`; perf `xtask -- perf-receipt` | #1264 fixture Linux+Windows pass at `1af55bb3` (tiny fixture, not starter); #869 no fixed-runner receipt cited in #1137 | missing |
| C3 | Honest CLI protocol/cache + bounded dynamic-loading claim | #866/#1066 (reopened — unsupported closure, see closed-vs-unfinished-audit.md)/#1067/#872; #1154 credited | `local_release_command.rs` / `ReleaseCommand`; no `build_key` symbol on main (cache custody receipt missing) | #1160 cache Ga28 Product FAILED (Windows clippy, Linux Busy) 40/1/1 on cache target; #1268/#1269 defects open; journal17/0/0 at G `99479ff8` is data-only, unwired (#1270) | missing |
| C4 | Validated current-v2 requirements/slice graph; obsolete machinery retired only after parity | #915–#920 (#920 retirement) | `docs/reference/SPEC_SYSTEM.md`; `.adze/goals` migration artifacts | No parity/retirement receipt cited; #915/#920 open at audit | missing |
| C5 | Current docs/support/known-gap reconciliation + read-only swarm-to-public handoff | #873/#881 | This file; `SUPPORT_TIERS.md` (2026-11-03), `NOW_NEXT_LATER.md` (2026-07-19, stale), `KNOWN_RED.md` | Packet `d2791474` (#1298) refreshes identity only, receipts empty; support ledger predates `1af55bb3` landings | stale |
| C6 | Separate recorded maintainer release decision | #325 (Option B audit-only), #1125 | — (decision record, no source symbol) | #1125 open, no maintainer choice recorded (#853 body); #325 held, no publish authorization | missing |

## Reading rules

- A bounded landed sub-slice (e.g. #1258, #1260, #1264) is credited at its own
  G=M identity; it does not close its Gate checkbox or parent owner.
- `stale` receipts must be re-executed on the selected immutable candidate
  before any Gate claim; `missing` rows need a first gate-scope execution.
- Public promotion/tags/signing/publishing remain #325-held; this map is
  audit-only and makes no release claim.

## Adversarial recheck (2026-11-29, against origin/main d2791474)

Independently re-verified via gh + source on d2791474; repairs to prior drafts:

- CONFIRMED: #1066 CLOSED 2026-11-19T16:55:25Z, #1058 CLOSED 2026-11-19T16:53:33Z, #1187 CLOSED 2026-11-03T22:04:37Z; #1065/#880/#853 OPEN. PR#1280 body verbatim "This does not close #1066"; PR#1272 "#1058 stays open ... it does not close #1058"; PR#1258 "#1187 stays open / #1187 remains open". Checkbox counts re-counted: #1066 7 unchecked, #1058 10, #853 20.
- CONFIRMED symbols: runtime/src/document.rs:90 pub struct AdzeDocument, runtime/src/parser_v4.rs:378 parse_document, runtime/src/__private.rs:619 parse_document, xtask/src/local_registry_starter.rs:104 ReleaseCommand::new / :177 capture.
- REPAIR 1 (owner-state premise): rows A2/B2/C3 and the status-key text said owners "remain open". #1058/#1066/#1187 are in fact CLOSED (unsupported keyword auto-closures, see closed-vs-unfinished-audit.md). Correct reading: no checkbox is proved at gate scope regardless of that closed state; closure does not supply a gate receipt.
- REPAIR 2 (C3): "cache build_key=None" is unsupported - repo-wide search on d2791474 finds zero hits for build_key or OwnedCleanupReceipt. Replace with: no such symbol exists on main; cache custody receipt is missing, which is why C3 stays missing.
- REPAIR 3 (#1187 audit wording): the closing commit e662e83f itself mentions #1187 in its subject "(#1187) (#1258)". Correct claim: no commit on origin/main after e662e83f mentions #1187.
- RE-RUN focused test: cargo test -p adze --features pure-rust --test typed_ast_contract typed_ast_contract_left_associative_addition -- --exact = 1 passed / 0 failed / 0 ignored / 4 filtered out. Still single-row only, B5 remains stale not proved.
- Net verdict unchanged: 0/20 proved, 12 stale, 8 missing; 3 unsupported closures to reopen. Audit-only, #325 Option B, no public mutation.
