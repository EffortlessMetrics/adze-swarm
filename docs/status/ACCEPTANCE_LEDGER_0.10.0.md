# 0.10.0 Acceptance Ledger — v1.4 (2026-12-15)

> This ledger describes `main` at `6c597dba` on 2026-12-15 and is kept as a
> record. Its queue and issue states are out of date. For the current status,
> see the [objective audit](PRODUCT_OBJECTIVE_AUDIT.md) and [#853](https://github.com/EffortlessMetrics/adze-swarm/issues/853).

Owner: release-qualification campaign under #853. This file is the working
map from gate rows to implementation, proof, and blockers. It does not
satisfy any gate by itself; only executed proof on the recorded head counts.

- Ledger head: `6c597dba` (origin/main at write time; was `955319ce` at v1.3,
  `5d6fda04` at v1.2, `ec125ef9` at v1.1, `a6a908ae` at v1).
- State vocabulary (a pilot is not acceptance): `implemented` (code written) →
  `locally qualified` (focused proof with counts on a named head) →
  `reviewed` (substantive diff review recorded) → `queued` (merge-queue
  entry) → `merged` (on main) → `qualified on main` (post-merge proof
  re-run). Rows below use these states; anything less than `qualified on
  main` is named as such.
- **Post-merge re-runs performed at v1.4** (integrator, not inherited from
  the PR head): the prelude-hygiene change has 8,251 `adze-tool` tests and a
  35-test downstream fixture; `#1452`'s Windows suite executed 20/20 natively
  in the merge group before landing; `#1494`'s journey ran 1/1 in 443.62 s and
  its negative controls 5/5 three consecutive times.
- Older executed evidence at `b8b047ff` / `a6a908ae` is retained where the
  owning crate has not changed since; rows name their head.
- Provenance tags: `AUDIT-2026-12-14` (read-only audits),
  `LANE-2026-12-14` / `LANE-2026-12-15` (implementation-lane outcomes),
  `CARRY-2026-12-12` (Dec-12 #853-body status, NOT re-verified).
- Open issues at write time: 90. Gate checkboxes in #853 body: 40 unchecked.
- Release-candidate reality: no Gate C row has a current-candidate receipt.
  Gate C work is deliberately deferred until the claim-essential rows below
  reach `qualified on main`; that is the freeze point. C1's derivation
  machinery now exists (#1488) but has no live-candidate run by design.

## Pipeline state at write time

- `merged` 2026-12-15 (this cycle, in order): #1451 (`6cdeeb7a`),
  #1454 (`09569d90`), #1462 (`fd2860dc`), #1465 (`592b0c9d`),
  #1466 (`800246e8`), #1468 (`9fc1397e`), #1469 (`1756649c`),
  #1471 (`4770d08b`), #1478 (`e0b68acf`), #1475 (`c0e3895f`),
  #1481 (`730f4891`), #1484 (`028be1f7`), #1486 (`280d0979`),
  #1487 (`17bcf080`), #1488 (`9010b6f8`), #1489 (`a33e4504`),
  #1452 (`0edea50b`), #1493 (`62a4d210`), #1494 (`6c597dba`).
  Earlier cycles are recorded in v1.3.
- Queue at write time: #1490 (carrier entry), #1495 (one GLR failure per
  frontier), #1496 (schema-bound query execution) armed. #1492 (alias
  stride) and #1477 (cfg-test scope) are filed and unstarted/stacked.
- Fourth wave (2026-12-15): 12 lanes landed. The ones that changed the
  ledger's substance: field origins now consumed end to end (#1471),
  generated cardinality pinned by a runnable oracle (#1468) with one of its
  three defects fixed (#1484) and one blocked on projection admission
  (#1483), silent tablegen fallbacks closed (#1469/#1481/#1493), dead
  uncompiled lexer deleted (#1469), blocking no-panic ceiling designed and
  pending (#1476/#1477), executed reliability campaign (#1475) with two
  release-blocking defects filed (#1473/#1474), prelude hygiene for
  downstream shadowing (#1489), provenance derivation (#1488), authoritative
  proof wiring with executed support rows and 12 negative controls (#1494),
  and the ADR for the extraction crash (#1487/#1480).
- **Overclaim corrected again**: #1444's "Closes #1187" was wrong (IR seam
  only). #1471 closed the transformation-consumption gap; #1187 itself stays
  open with four named remainders (nested repetition admission,
  multi-alternative targets, generated carrier identity, `Some(empty)`).
  #1187 is the standing calibration case: a representation change is not a
  consumer proof.
- **Filing discipline this cycle**: every deferred defect got an owner
  (#1463/#1464 mandatory differential gaps, #1467 field transport,
  #1470/#1482/#1492 tablegen silent fallbacks, #1472/#1483 projection
  admission, #1473/#1474 runtime crashes, #1477 scanner scope, #1479/#1485
  snapshot/matrix drift, #1480 extraction depth, #1491 count guards).
- Backlog deltas: **closed on executed evidence** — #974/#975/#976/#977
  (conformance, receipts verified), #1085/#1086/#1189/#1062/#892/#1031/#1000
  (post-merge reruns at the merged head), #1470 (closed by #1481), #1479
  (closed by #1486). Open count 95 → 90 while filing 16 new bounded issues.
- #853 remains OPEN. No gate row claims more than the evidence above.

## Cycle 2026-12-15 — row deltas (overrides cells in the tables below)

Read this section with the tables: it records what moved this cycle and what
did **not**. Where a table cell still reads as older state, this section wins.

- **A2 → `qualified on main` (bounded).** The remaining support-ledger rows
  were executed through `xtask proof run` (#1494): package-wide `glr_` 132,
  `parse_error` 91, `external_scanners` 11,279 selected / 11,247 executed /
  0 failed / 32 listed-ignored, 15 CLI rows in one shared compile batch
  (1,421 s). Twelve negative controls were demonstrated through the real
  entry point (zero-selected, zero-executed, ignored-only, wrong profile,
  cancelled, partial, failed-as-success, stale/revoked/withdrawn
  authorization). **Two runner defects were found and fixed** — cargo reports
  the library harness as `["cdylib","rlib"]` (so `--lib` selection silently
  dropped every unit test) and libtest's `should panic` annotation broke
  receipt ID matching. Earlier "zero selection" records for rows 11-14 were
  runner bugs, not source regressions. Hosted negative exercise remains
  unexecuted (needs a dispatch).
- **A3 → `qualified on main` for the checkout-built path.** #1459's journey is
  now selected by the product path filter and executed in the required Linux
  job (1 passed, 443.62 s). The installed/package-first path stays with
  #880/A5.
- **A4 → `partially qualified`.** #1030's premise (native failure reparsed
  through typed LR) was verified already fixed (#1090); the real defect found
  there — one failure frontier reported twice — is fixed (#1495) with 0
  `try_transform` calls on syntax failure as the falsifier. Two remainders
  are named: resource refusals still project as `UnexpectedToken` at a
  fabricated `0..1` span (#1211), and infallible generated extraction still
  aborts (#1480, ADR proposed in #1487).
- **A5 → `implemented, unqualified`.** `package_first_qualified` is now
  **derived from seven computed predicates** with per-predicate negative
  controls (#1488), and old receipts correctly fail closed. No live
  12-crate candidate run exists — that is the freeze gate, not a code gap.
- **A6 → `partially qualified`.** LR-transformed origins are consumed end to
  end on a real parse (#1471: `Repeat` 0/1/n, `RepeatOne` 1/n, sibling
  optional), and the generated transport can express the split entry
  (#1490). Three field-transport defects remain tracked (#1467 item 1,
  #1483 multi-alternative admission, #1472 as landed).
- **A7 → `unchanged`.** Pins are still stale; reconciliation is a frozen-
  candidate activity (#873).
- **B2 → `qualified on main` for the fail-closed paths.** Three silent
  fallbacks became typed refusals (#1469 LHS column, #1481 legacy alias,
  #1493 alias-map offset) with cross-authority parity tests, and 540 lines of
  uncompiled buggy v1 lexer were deleted. Residual: alias **stride** clamp
  (#1492).
- **B4 → `partially qualified`.** The trailing-extra containment gap
  (mandatory, unowned since #861 closed) is fixed at the producer (#1478:
  `16..23 → 16..22`, extra becomes a sibling, 13,074 tests with 4
  pre-existing snapshot failures proven pre-existing). Execution-time
  schema binding is implemented (#1496) with an additive checked entry; the
  string `matches_document` remains unchecked by design. Composite
  predicate text stays a declared non-claim (#878/#873).
- **B6 → `partially qualified`.** Blocking no-panic policy with an audited
  ceiling is implemented and queued (#1476); the scanner's `cfg(test)` scope
  is fixed but stacked behind it (#1477: production findings 2,357 → 1,022,
  0 pairs increased). The executed reliability campaign landed (#1475) and
  immediately produced two release-blocking defects (#1473 complete-document
  validation, #1474 typed-extraction abort).
- **B7 → `partially qualified`.** Journey executed and required; Windows
  doctor cancellation proved by native execution, not skip (#1452: 20/20
  under `x86_64-pc-windows-msvc`). Edit/break/repair, preserved-consumer
  upgrade, config DSL and cookbook journeys remain open (#1138/#1139/#1129/
  #882).
- **C1 → `implemented, unqualified`.** Parked at the freeze by design.

### Corrections to how this ledger is read

- A row is only `qualified on main` when a post-merge run exists at the
  landed head. Ten PRs this cycle were merged with PR-head receipts only;
  the next revision re-runs their focused batteries rather than inheriting
  the queue's result.
- Two "closed" issues were closed on evidence (#1470, #1479), not on a
  commit message. Three merged PRs read as closing issues they did not
  (#1444→#1187; #1476 does not complete #867's hosted exercise).
- `#1490`'s API baseline regeneration and `#1496`'s six-profile refresh both
  revealed that the API baselines had drifted since #1466. The baselines are
  a compiler-derived artifact; the `extractor` line records the actual
  nightly, and a follow-up should pin the extractor toolchain so future
  deltas are comparable.

## Gate A — useful candidate and working delivery

| Row | Capability | Existing implementation (head) | Missing proof / implementation | Owner | Lane / receipt | Landed | Blockers |
|---|---|---|---|---|---|---|---|
| A1 | Reviewed-head admission, integration qualification, refusal/revocation/cancellation | Cheap admission + merge-group qualification deployed (#1028 workaround: full Ready CI before queue) | Gate-scope negative/revocation/cancellation executed receipts | #1025–#1028, #995 (OPEN) | CARRY-2026-12-12; partial A2 evidence today | — | #1026/#1028 deployed-entrypoint controls unexecuted (AUDIT-2026-12-14 A2 gap 2) |
| A2 | Authoritative selected proof executes nonzero work | Executed-proof runner + validators + Batch-1 ledger execution + 1 strict canary, all passing on `b8b047ff` | **Executed by #1494**: all remaining rows + 12 gate-scope controls; hosted negative exercise unexecuted (dispatch-only) | #1058, #995, #998 (OPEN) | AUDIT-2026-12-14: `support_tier_proof_commands` 19 passed; `executed_proof` 24 passed; `proof_receipts` 15 passed; `test_support_tier_qualification.py` 8/8; `package_wide_executed` Batch 1 (567+17+5 rows); `proof run` canary 1/1 + `proof validate` strict | — | Remaining batches incl. `adze` package-wide `glr_`/`parse_error` rows; #1026/#1028 controls |
| A3 | Ordinary init/build/test, target-context, file preservation | init battery 16/16, target-context 8/8, rejects 2/2, quickstart 14/14 (all `b8b047ff`); **staging-ownership remainder CLOSED by evidence: #1092 (`9a80e92a`, ancestor of main) implements exclusive `claim_staging_dir` + no-replace commit with 4 deterministic unit tests (verified present + load-bearing 2026-12-14); #997 then closed as evidence-backed triage — no code manufactured** | Installed first-hour journey as one path (#874/#880) | #1073 (CLOSED), #874 (OPEN), #880 (OPEN) | AUDIT-2026-12-14 + LANE-2026-12-14 (`--bin adze staging` 6/6; revert-to-delete red; restore green) | #1092, #1459 (checkout-built journey) | #1459 covers checkout-built; installed path is #880 |
| A4 | Truthful invalid input, no prefix success, one-time fallible conversion, no extraction after syntax failure | Lexical-failure-after-prefix rejection (#1174), typed capacity errors, fallible extraction (#864) | Current-head executed invalid-input battery as a gate row | #875, #1174, #864, #985 (mixed) | CARRY-2026-12-12 | #1425 (numeric conversion), #1434 (lexer admission) | Needs a named executed battery at the frozen candidate |
| A5 | Full package-first first-hour journey without checkout leakage | Outside-checkout journey machinery (`local-release-receipt.yml`) | Same-candidate Linux+Windows receipts with `package_first_qualified` true | #880 (OPEN) | AUDIT-2026-12-14 C2a: only stale `84e45295` pair, both `package_first_qualified:false` | — | Candidate freeze required first (C1); then dispatch receipts |
| A6 | Ambiguity/projection + ordinary values pass independent semantic assertions | Dangling-else nearest-else + ambiguity records (#1438); delimited repetition exact values (#1437); query options (#1440); serializers (#1441); RepeatOne (#1442); LR origins (#1444); leaf RepeatOne admitted end-to-end (`merged` #1449); matrix rows closed against landed evidence (`merged` #1458: undelimited-Vec + keyword-boundary Proved, bracket/compound re-recited, RepeatOne row, #1426 partial, word-span/trybuild kept as gaps) | #1031 clean-after-failure/reuse + actual-route acceptance; remaining matrix gaps (#863 cardinality, word-leaf spans, ts-backend transforms, trybuild, scanners, hidden/inline/supertype/empty-nullable) | #1031, #876, #1187, #1061, #1165, #981 (all OPEN) | AUDIT-2026-12-14 + #1449 proof + #1458 proof (matrix 11/11, example sample green) on `5d6fda04` | #1437, #1438, #1440, #1441, #1442, #1444, #1449 | Matrix gaps keep owners in-matrix; #1187 residual narrowed to nested/nullable forms |
| A7 | Source/version/platform receipts support advertised core claims | Support-tiers validator + ledger agreement (30 unique rows == 30 ledger rows; 39-pin counts occurrences) | Claim-by-claim reconciliation at the frozen candidate | #873 (OPEN) | LANE-2026-12-14 (proof lane: pin-vs-ledger is units difference, no fix); AUDIT-2026-12-14 C5 | — | Stale pins (packet `b26bd4d8`, journeys `84e45295`); reconcile after freeze |

## Gate B — architecture and product contract

| Row | Capability | Existing implementation (head) | Missing proof / implementation | Owner | Lane / receipt | Landed | Blockers |
|---|---|---|---|---|---|---|---|
| B1 | One deterministic + one streaming owner, central selection, native failure authority | Canonical LR/streaming GLR ownership, shared actual-table dispatch, Arc flat store | Acceptance reconciliation of still-OPEN owners (not re-audited today) | #895, #896, #898, #901, #1068 | CARRY-2026-12-12 | — | Reconcile, don't re-implement |
| B2 | Admitted compiler identities, normalization, positional origins, emission | Checked lexer admission (#1434, 6/6 `lexer_admission` on b8b047ff); RepeatOne origins (#1442); LR preservation (#1444, IR seam) | Tablegen/runtime admission of transformed origins (fail-closed by design); #1061 shared fixture + consumption; #1165 lossy decoder; #981 alias remap | #1429 (CLOSED), #1130, #1061, #1165, #981 (OPEN) | AUDIT-2026-12-14: #1429 sub-row PROVED-TODAY (bounded) | #1434, #1442, #1444 | Consumer-side admission lanes; #1187 residual (field lane active) |
| B3 | One canonical flat document, bounded construction/traversal/clone/drop, explicit adapters | Flat SyntaxTree, projection work (#1038 addrs #1438) | Acceptance reconciliation (not re-audited today) | #859, #899, #901, #1068 | CARRY-2026-12-12 | #1438 (projection slice) | #899/#901 retirement vs adapter bounds |
| B4 | Canonical schema + matcher, document-backed compat, complete selected equivalence | Document query options (#1440: 7+9 query tests); serializer preservation (#1441: 2 round-trip tests); **independent differential pilot + validated-refusal rows (`merged` #1450/#1455/#1457, tests-only: 4/4 + matrix 5/5 + pilot 3/3, neighbors green): schema-bound refusal exists (#1150) and is now pinned; execution-binding half (no schema handle on `matches_document`) recorded as residual on #861** | Execution-time schema binding landed (#1496, additive checked entry); full capture matrix + cookbook migration remain | #861, #870, #878 (OPEN) | AUDIT-2026-12-14 B4 rows + pilot proof 3/3 on `ec125ef9` | #1440, #1441, #1450 | #861 boundary (validated-refusal) is the hard remainder; pilot header records extension plan |
| B5 | Useful grammar/diagnostic/GLR/compat boundaries, fallible extraction | Lexer refusal names authored file; downstream build rejects-then-recovers; fallible leaf transforms; **duplicate-root refusal macro (#1451, requeued after #1461) + tool companion (#1454, queued behind it): identical spanned diagnostic on both paths, red/green + full batteries green; bundled grammars stripped by `merged` #1461 (207 inert annotations, 0 additions, golden 15/15)** | Wider author-error experience guide (#1130: unknown-symbol `merged` #1456; tool companion queued); full-matrix closeout (#876: #1458 `merged`) | #1130, #876, #864 (OPEN) | AUDIT-2026-12-14 + #1451/#1454/#1456 proofs on `5d6fda04` lineage | #1434, #1456, #1458, #1461 | Refusals composed-requalifying in queue; unknown-symbol + matrix integrated |
| B6 | Scoped no-panic policy, bounded reliability evidence, intentional per-profile APIs, downstream compat | Malformed-GLR-table hardening (runtime path); **canonical-driver `try_rule` fail-closed (`merged` #1448); skewed grammar/table LHS index now `InvalidTable` (`merged` #1460, one reachable panic removed, full per-site triage in PR body)** | Blocking policy queued (#1476) + scanner scope stacked (#1477); replay executed (#1475, defects #1473/#1474); API inventory landed (#1466); preserved-consumer upgrade open | #867, #879, #871, #1072 (OPEN) | LANE-2026-12-14: #1448 7/7 edge + 234 lib + 44+4 driver; #1460 panic-first red → 27/27 + 258/258 lib + 212 result lines green | #1448, #1460 | #867 blocking wiring; #879 executed-replay half; #871/#1072 downstream proof |
| B7 | Working developer journeys and compiled recipes | Doctor probes (#1435/#1436: 12+15 tests green); config-DSL samples; recipes; **one-command checkout-built first-hour journey (`merged` #1459: init→build→test→parse→query→diagnostics→doctor, 1/1 in 469.70 s, exact-output receipt)** | Installed first-hour (#880); edit-break-recovery (#1138); preserved-consumer upgrade (#1139); observed tasks (#1140); cookbook (#882). **Path-filter wiring landed and executed (#1494)** | #874, #1128, #1129, #1138, #1139, #1140, #882 (OPEN) | LANE-2026-12-14 (doctor; #1447 filed for the Windows gap) + #1459 journey receipt | #1435, #1436, #1459 | #880 installed binary; #1459 is checkout-built by design and says so twice |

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

- #1490 (LR-split repeat entry in the generated transport, #1472): `queued`
  after a rebase that dropped a production `expect` added by the lane. The
  carrier gains `entry`; `entry == helper` keeps every existing descriptor
  valid; validation is a rule-width check with execution-time ids as the
  backstop. Developer-visible signature change, no schema bump.
- #1495 (one native GLR failure per frontier, #1030): `queued`. #1030's
  premise was verified already fixed (#1090); the defect found in that seam
  was duplicate emission of one frontier, now deduped by
  (span, reason, expected) with 0 `try_transform` calls on syntax failure as
  the falsifier.
- #1496 (schema-bound query execution, #1464): `queued`. Additive checked
  entry; `Query` gains two fields (breaking for external struct literals).
  Also refreshes all six API profiles because they had drifted since #1466.
- #1476 (blocking no-panic policy, #867): still open. Its ceiling regeneration
  must be re-audited against whatever base it lands on; #1477 is stacked
  behind it and cannot regenerate on main-based work.
- Post-merge proof still owed for every merged row: the merge queue is
  admission + compositional qualification, not the `qualified on main`
  state. Specific re-runs owed next revision: the prelude-hygiene snapshot
  set, the provenance predicate suite, and the journey under the product
  lane (already executed there, 443.62 s, but not re-run after later merges).

## Fourth-wave lanes (dispatched 2026-12-15 from `955319ce`)

Each lane owns disjoint files; overlapping seams are held by the integrator.

- Field origins (#1187/#981): nested + nullable occurrence through producer
  metadata → document projection → typed CST for one real generated grammar.
- Canonical schema (#1061/#1165/#863): the two concrete cardinality defects
  first, then lossy-metadata transport, then the shared node schema.
- Compiler debt (#985/#1059/#1060 + #1460 residuals): delete dead
  `runtime/src/simd_lexer.rs`; remove `generate_ts_rules` unknown-LHS and
  `resolve_alias_symbol` silent fallbacks; reconcile the three issues
  honestly rather than claiming them.
- Panic policy (#867): run the existing checker on the published production
  inventory, dispose of the 3 expired exceptions individually, wire blocking
  mode, and demonstrate a controlled prohibited panic fails the entry point.
- Runtime reliability (#1071): bounded generated/streaming replay with seeds,
  minimized defects, clean-after-failure, bounded nesting, NUL/UTF-8,
  field/alias and nullable/repetition classes.
- Public API (#1072/#871): the missing `tree-sitter-standard` snapshot, then
  a per-release-package classification; no wholesale facade cleanup.
- Release provenance (#1065): derive `package_first_qualified` from verified
  predicates with negative controls; flipping the constant is not a fix.
- Authoritative proof (#1058/#995/#998): wire `cli/tests/first_hour_journey.rs`
  into the product-proof path filter, batch support obligations, finish the
  six negative controls.
- Governance (#915–#920): parity table; #920 retirement only if parity is
  demonstrable, otherwise a per-enforcement-point blocker.
- Backlog reconciliation: classify all 90 open issues by actual in-tree
  evidence; surface overclaims and the differential-testing remainders.

## How to maintain this file

- Append rows only with executed proof (command + selected/executed/passed/failed
  + head). PR-level checks are admission, not acceptance.
- When the candidate freezes, re-verify every PROVED-TODAY line whose head is
  not the frozen hash and update the head note.
- Stale pins must never be relabeled as current-candidate evidence; record the
  commit distance (ancestor-verified) instead.
