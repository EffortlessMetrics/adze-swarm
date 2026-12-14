# 0.10.0 Acceptance Ledger — v1 (2026-12-14)

Owner: release-qualification campaign under #853. This file is the working
map from gate rows to implementation, proof, and blockers. It does not
satisfy any gate by itself; only executed proof on the recorded head counts.

- Ledger head: `5d6fda04` (origin/main at write time; was `ec125ef9` at v1.1, `a6a908ae` at v1).
- State vocabulary (a pilot is not acceptance): `implemented` (code written) →
  `locally qualified` (focused proof with counts on a named head) →
  `reviewed` (substantive diff review recorded) → `queued` (merge-queue
  entry) → `merged` (on main) → `qualified on main` (post-merge proof
  re-run). Rows below use these states; anything less than `qualified on
  main` is named as such.
- Most executed evidence below was taken at `b8b047ff` (#1443, one commit
  behind). Rows affected by #1444 (ir repeat origins through LR) are marked;
  post-merge reruns covered `optimizer_repeat_origin_lr` (2 passed),
  `optimizer_repeat_origin_remap` (4 passed), `repeat_field_origin`
  (13 passed) on `a6a908ae`.
- Provenance tags: `AUDIT-2026-12-14` (today's three read-only audits),
  `LANE-2026-12-14` (today's implementation-lane outcomes),
  `CARRY-2026-12-12` (Dec-12 #853-body status, NOT re-verified today).
- Open issues at write time: 92. Gate checkboxes in #853 body: 40 unchecked.

## Pipeline state at write time

- Merge queue: #1445 pos 1, #1451 pos 2, #1452 pos 3 (all re-queued
  2026-12-14 after the queue drained; each `gh pr merge` arms one entry).
- `merged` 2026-12-14: #1448 (`d79185e0`), #1449 (`e59221cf`), #1450
  (`5d6fda04`), #1446 (`ec125ef9`), #1444 (`a6a908ae`). #1441/#1442/#1443
  merged 2026-12-13.
- Third-wave lanes active (branched 2026-12-14): validated-refusal (#861),
  differential-matrix expansion (#861), panic sweep (#879), grammar-matrix
  closeout (#876), first-hour journey (#874), tool-side root companion
  (#1130), unknown-symbol diagnostics (#1130).
- Backlog deltas today: #1447 filed (Windows doctor-cancellation proof);
  #1187 reopened (#1444's "Closes #1187" was an overclaim — IR seam only).
  #853 confirmed still OPEN.

## Gate A — useful candidate and working delivery

| Row | Capability | Existing implementation (head) | Missing proof / implementation | Owner | Lane / receipt | Landed | Blockers |
|---|---|---|---|---|---|---|---|
| A1 | Reviewed-head admission, integration qualification, refusal/revocation/cancellation | Cheap admission + merge-group qualification deployed (#1028 workaround: full Ready CI before queue) | Gate-scope negative/revocation/cancellation executed receipts | #1025–#1028, #995 (OPEN) | CARRY-2026-12-12; partial A2 evidence today | — | #1026/#1028 deployed-entrypoint controls unexecuted (AUDIT-2026-12-14 A2 gap 2) |
| A2 | Authoritative selected proof executes nonzero work | Executed-proof runner + validators + Batch-1 ledger execution + 1 strict canary, all passing on `b8b047ff` | Full-ledger batches beyond Batch 1; gate-scope negative/zero/ignored controls | #1058, #995, #998 (OPEN) | AUDIT-2026-12-14: `support_tier_proof_commands` 19 passed; `executed_proof` 24 passed; `proof_receipts` 15 passed; `test_support_tier_qualification.py` 8/8; `package_wide_executed` Batch 1 (567+17+5 rows); `proof run` canary 1/1 + `proof validate` strict | — | Remaining batches incl. `adze` package-wide `glr_`/`parse_error` rows; #1026/#1028 controls |
| A3 | Ordinary init/build/test, target-context, file preservation | init battery 16/16, target-context 8/8, rejects 2/2, quickstart 14/14 (all `b8b047ff`); **staging-ownership remainder CLOSED by evidence: #1092 (`9a80e92a`, ancestor of main) implements exclusive `claim_staging_dir` + no-replace commit with 4 deterministic unit tests incl. colliding-dir sentinel preservation (verified present + red/green load-bearing 2026-12-14)** | Installed first-hour journey as one path (#874/#880) | #997 (OPEN, triage decision to close), #1073 (CLOSED), #874 (OPEN) | AUDIT-2026-12-14 + LANE-2026-12-14 (`--bin adze staging` 6/6; revert-to-delete red 1 failed; restore green) | #1092 | #997 close is maintainer triage, not code |
| A4 | Truthful invalid input, no prefix success, one-time fallible conversion, no extraction after syntax failure | Lexical-failure-after-prefix rejection (#1174), typed capacity errors, fallible extraction (#864) | Current-head executed invalid-input battery as a gate row | #875, #1174, #864, #985 (mixed) | CARRY-2026-12-12 | #1425 (numeric conversion), #1434 (lexer admission) | Needs a named executed battery at the frozen candidate |
| A5 | Full package-first first-hour journey without checkout leakage | Outside-checkout journey machinery (`local-release-receipt.yml`) | Same-candidate Linux+Windows receipts with `package_first_qualified` true | #880 (OPEN) | AUDIT-2026-12-14 C2a: only stale `84e45295` pair, both `package_first_qualified:false` | — | Candidate freeze required first (C1); then dispatch receipts |
| A6 | Ambiguity/projection + ordinary values pass independent semantic assertions | Dangling-else nearest-else + ambiguity records (#1438); delimited repetition exact values (#1437); query options (#1440); serializers (#1441); RepeatOne (#1442); LR origins (#1444); leaf RepeatOne admitted end-to-end (`merged` #1449) | #1031 clean-after-failure/reuse + actual-route acceptance; #876 full-matrix closeout; #1187 nested/nullable/multi-alternative + consumer wiring of transformed origins (#1444 overclaim corrected) | #1031, #876, #1187, #1061, #1165, #981 (all OPEN) | AUDIT-2026-12-14 + #1449 proof: dangling-else 4+16+3; delimited 1; origins 13 (b8b047ff) + 2+4+13 reruns; tablegen 257 + adze 492 + transport 12 + consumer child 6 (a6a908ae) | #1437, #1438, #1440, #1441, #1442, #1444, #1449 | #1187 residual narrowed to nested/nullable forms; matrix closeout evidence per row |
| A7 | Source/version/platform receipts support advertised core claims | Support-tiers validator + ledger agreement (30 unique rows == 30 ledger rows; 39-pin counts occurrences) | Claim-by-claim reconciliation at the frozen candidate | #873 (OPEN) | LANE-2026-12-14 (proof lane: pin-vs-ledger is units difference, no fix); AUDIT-2026-12-14 C5 | — | Stale pins (packet `b26bd4d8`, journeys `84e45295`); reconcile after freeze |

## Gate B — architecture and product contract

| Row | Capability | Existing implementation (head) | Missing proof / implementation | Owner | Lane / receipt | Landed | Blockers |
|---|---|---|---|---|---|---|---|
| B1 | One deterministic + one streaming owner, central selection, native failure authority | Canonical LR/streaming GLR ownership, shared actual-table dispatch, Arc flat store | Acceptance reconciliation of still-OPEN owners (not re-audited today) | #895, #896, #898, #901, #1068 | CARRY-2026-12-12 | — | Reconcile, don't re-implement |
| B2 | Admitted compiler identities, normalization, positional origins, emission | Checked lexer admission (#1434, 6/6 `lexer_admission` on b8b047ff); RepeatOne origins (#1442); LR preservation (#1444, IR seam) | Tablegen/runtime admission of transformed origins (fail-closed by design); #1061 shared fixture + consumption; #1165 lossy decoder; #981 alias remap | #1429 (CLOSED), #1130, #1061, #1165, #981 (OPEN) | AUDIT-2026-12-14: #1429 sub-row PROVED-TODAY (bounded) | #1434, #1442, #1444 | Consumer-side admission lanes; #1187 residual (field lane active) |
| B3 | One canonical flat document, bounded construction/traversal/clone/drop, explicit adapters | Flat SyntaxTree, projection work (#1038 addrs #1438) | Acceptance reconciliation (not re-audited today) | #859, #899, #901, #1068 | CARRY-2026-12-12 | #1438 (projection slice) | #899/#901 retirement vs adapter bounds |
| B4 | Canonical schema + matcher, document-backed compat, complete selected equivalence | Document query options (#1440: 7+9 query tests); serializer preservation (#1441: 2 round-trip tests); **independent differential pilot (`merged` #1450): 3 tests, Adze-vs-upstream same-source facts + normalized captures + predicate, matcher untouched** | Schema-bound query-compilation refusal; full capture matrix (repeats/rollback/UTF-8/alias/extras); #882 cookbook migration | #861, #870, #878 (OPEN) | AUDIT-2026-12-14 B4 rows + pilot proof 3/3 on `ec125ef9` | #1440, #1441, #1450 | #861 boundary (validated-refusal) is the hard remainder; pilot header records extension plan |
| B5 | Useful grammar/diagnostic/GLR/compat boundaries, fallible extraction | Lexer refusal names authored file; downstream build rejects-then-recovers; fallible leaf transforms; **duplicate-root refusal (`queued` #1451): spanned diagnostic naming both types, red 1/2 → green 3/3 both profiles + 21-target, neighbors 110+35+35+35** | Wider author-error experience guide (#1130: unknown-symbol raw IDs next; tool-side first-wins root companion); full-matrix closeout (#876) | #1130, #876, #864 (OPEN) | AUDIT-2026-12-14 + #1451 proof on `ec125ef9` | #1434 | Same as B2 residual |
| B6 | Scoped no-panic policy, bounded reliability evidence, intentional per-profile APIs, downstream compat | Malformed-GLR-table hardening (runtime path); **canonical-driver `try_rule` fail-closed (`merged` #1448)** | Broader panic-exception sweep (#879); per-profile API inventory + preserved-consumer upgrade (#871/#1072) | #867, #879, #871, #1072 (OPEN) | LANE-2026-12-14: 7/7 edge + 234 lib + 44+4 driver + 2 contracts; PR #1448 pos 3 | #1448 | #879 sweep; #871/#1072 downstream proof |
| B7 | Working developer journeys and compiled recipes | Doctor probes (#1435/#1436: 12+15 tests green); config-DSL samples; recipes | Installed first-hour as one journey; edit-break-recovery; observed-task harnesses | #874, #1128, #1129, #1138, #1140, #882 (OPEN) | LANE-2026-12-14 (doctor: already on main, #1447 filed for the one Windows gap) | #1435, #1436 | #880 installed binary (external to #1131 by design) |

## Gate C — candidate freeze and handoff

Per AUDIT-2026-12-14 (full per-row evidence in session record; head
`b8b047ff`, now one commit behind). Global finding: **zero Gate C receipts
exist at the current hash**; every pin below is stale.

| Row | Capability | Stale pin | Missing / regen | Owner |
|---|---|---|---|---|
| C1 | Release graph + provenance battery | Packet pins `b26bd4d8` (93 behind); GATE_C map executed at `d2791474` | Re-run C1 battery + served-lock seam re-verification at freeze; `promotion-packet --receipt` per candidate-receipt-plan §6 | #1065 (OPEN) |
| C2a | Same-candidate Linux/Windows package-first | `84e45295` pair (56 behind), both `package_first_qualified:false` | Freeze, then `local-release-receipt.yml` ×2 (linux+windows) + byte-compare | #880 (OPEN) |
| C2b | Fixed-runner performance | Advisory-only `50ef3675` workstation receipt | Full campaign: untimed oracle + Criterion save/replay on one named machine | #869 (OPEN) |
| C3 | Protocol/cache + dynamic-loading claim | None at any hash; #1154 refusal credited; #1064 CLOSED | Runner contract tests at freeze; #1067 custody after #1066 framing (reuse stays disabled) | #866/#1066/#1067/#872 (OPEN) |
| C4 | current-v2 requirements/slice parity, retirement after parity | No parity/retirement receipt | `policy-report` + per-issue parity in dependency order; #920 last | #915–#920 (#916 CLOSED, rest OPEN) |
| C5 | Docs/support/known-gap + swarm-to-public handoff | Dec-12 audits at `563b78b2`/`e8e4142d`; packet honestly declares incompleteness, zero receipts | `just pre-docs`; reconcile tiers/gaps/cookbook/doctor/query/lexical/API/perf; regen packet with `--check` | #873/#881 (OPEN) |
| C6 | Recorded maintainer decision for the public operation | #325 Option B audit-only recorded; correctly held, not overdue | None until C1–C5 receipted | #325 (OPEN) |

## In-flight acceptance (states per the vocabulary above)

- #1445 (xtask multi-journal whole-run receipts, #1270): `queued` pos 1
  (third queue entry; both prior dequeues were procedural composition
  churn — clean `merge-tree` composition onto current main proven twice,
  never a conflict).
- #1451 (duplicate-root diagnostic, #1130 B2/B5): `queued` pos 2.
  `locally qualified` + `reviewed`: red 1/2 → green 3/3 both profiles,
  neighbors green, on `ec125ef9`.
- #1452 (Windows cancellation proof, #1447 doctor residual): `queued` pos 3.
  `locally qualified` + `reviewed`: fail-before demonstrated (fixture test
  fails / doctor vacuous) → pass-after 20/20 independently re-run by the
  integrator on a Windows console host (`ec125ef9`); the headless-CI skip
  path is implemented but unexercised — merge-queue Windows qualification
  must show the tests EXECUTE there (a legitimate skip does not establish
  the Windows claim). Fixes #1447.

## How to maintain this file

- Append rows only with executed proof (command + selected/executed/passed/failed
  + head). PR-level checks are admission, not acceptance.
- When the candidate freezes, re-verify every PROVED-TODAY line whose head is
  not the frozen hash and update the head note.
- Stale pins must never be relabeled as current-candidate evidence; record the
  commit distance (ancestor-verified) instead.
