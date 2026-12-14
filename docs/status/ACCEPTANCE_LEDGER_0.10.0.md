# 0.10.0 Acceptance Ledger — v1.3 (2026-12-15)

Owner: release-qualification campaign under #853. This file is the working
map from gate rows to implementation, proof, and blockers. It does not
satisfy any gate by itself; only executed proof on the recorded head counts.

- Ledger head: `955319ce` (origin/main at write time; was `5d6fda04` at v1.2,
  `ec125ef9` at v1.1, `a6a908ae` at v1).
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
  (13 passed) on `a6a908ae`. #1459's first-hour journey executed 1/1 in
  469.70 s on `5d6fda04`; its post-merge state is `merged`, not re-run.
- Provenance tags: `AUDIT-2026-12-14` (read-only audits),
  `LANE-2026-12-14` / `LANE-2026-12-15` (implementation-lane outcomes),
  `CARRY-2026-12-12` (Dec-12 #853-body status, NOT re-verified).
- Open issues at write time: 90. Gate checkboxes in #853 body: 40 unchecked.
- Release-candidate reality: no Gate C row has a current-candidate receipt.
  Gate C work is deliberately deferred until the claim-essential rows below
  reach `qualified on main`; that is the freeze point.

## Pipeline state at write time

- `merged` 2026-12-13/15, in order: #1441, #1442, #1443, #1444 (`a6a908ae`),
  #1446 (`ec125ef9`), #1448 (`d79185e0`), #1449 (`e59221cf`),
  #1450 (`5d6fda04`), #1453 (`c153c07d`), #1455 (`ccef9530`),
  #1456 (`42beca65`), #1457 (`8177f0b7`), #1458 (`18821348`),
  #1459 (`c0b94059`), #1460 (`54547dd3`), #1461 (`955319ce`).
  #1453 is this file's own landing; #1461 is the grammar-root unblocker.
- Merge queue at write time: #1451 → #1454 → #1445 → #1452, in that order,
  all `CLEAN`/`MERGEABLE` at arm time. #1451/#1454 are the duplicate-root
  refusals whose previous groups failed; they are requeued *after* #1461 so
  their composed groups now include the stripped grammars.
- ROOT CAUSE, resolved (2026-12-14/15): the #1451 (macro) + #1454 (tool)
  duplicate-root refusals were correct for authored grammars but broke the
  bundled language packs, which carried dozens of INERT
  `#[adze::language]` annotations per module under the long-standing
  first-wins contract (codegen builds rules from all items; only
  `start_symbol` uses the first annotation; golden tests pin first-rooted
  behavior). #1461 removed 207 annotations across 8 files (0 additions),
  keeping the first = current start symbol; grammar checks and golden
  suites 15/15 are green on main. The lesson stands: PR-level checks passed
  and the broader composed suite caught the real incompatibility.
- Third wave (2026-12-14): all 7 lanes returned and merged (#1455–#1460).
- Fourth wave (2026-12-15, branched from `955319ce`): ten lanes dispatched —
  field origins (#1187/#981), canonical schema (#1061/#1165/#863), compiler
  debt (#985/#1059/#1060 + #1460 residuals), blocking panic policy (#867),
  runtime reliability replay (#1071/#879), public API denominator
  (#1072/#871), release provenance (#1065), authoritative proof wiring
  (#1058/#995/#998 + first-hour path filter), governance parity (#915–#920),
  and full-backlog reconciliation (90 open issues).
- Backlog deltas: #1447 filed (Windows doctor-cancellation proof, riding
  #1452); #1187 reopened (#1444's "Closes #1187" was an overclaim — IR seam
  only, tablegen/runtime admission still fail-closed). #853 remains OPEN.

## Gate A — useful candidate and working delivery

| Row | Capability | Existing implementation (head) | Missing proof / implementation | Owner | Lane / receipt | Landed | Blockers |
|---|---|---|---|---|---|---|---|
| A1 | Reviewed-head admission, integration qualification, refusal/revocation/cancellation | Cheap admission + merge-group qualification deployed (#1028 workaround: full Ready CI before queue) | Gate-scope negative/revocation/cancellation executed receipts | #1025–#1028, #995 (OPEN) | CARRY-2026-12-12; partial A2 evidence today | — | #1026/#1028 deployed-entrypoint controls unexecuted (AUDIT-2026-12-14 A2 gap 2) |
| A2 | Authoritative selected proof executes nonzero work | Executed-proof runner + validators + Batch-1 ledger execution + 1 strict canary, all passing on `b8b047ff` | Full-ledger batches beyond Batch 1; gate-scope negative/zero/ignored controls | #1058, #995, #998 (OPEN) | AUDIT-2026-12-14: `support_tier_proof_commands` 19 passed; `executed_proof` 24 passed; `proof_receipts` 15 passed; `test_support_tier_qualification.py` 8/8; `package_wide_executed` Batch 1 (567+17+5 rows); `proof run` canary 1/1 + `proof validate` strict | — | Remaining batches incl. `adze` package-wide `glr_`/`parse_error` rows; #1026/#1028 controls |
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
| B4 | Canonical schema + matcher, document-backed compat, complete selected equivalence | Document query options (#1440: 7+9 query tests); serializer preservation (#1441: 2 round-trip tests); **independent differential pilot + validated-refusal rows (`merged` #1450/#1455/#1457, tests-only: 4/4 + matrix 5/5 + pilot 3/3, neighbors green): schema-bound refusal exists (#1150) and is now pinned; execution-binding half (no schema handle on `matches_document`) recorded as residual on #861** | Schema-bound query-compilation refusal; full capture matrix (repeats/rollback/UTF-8/alias/extras); #882 cookbook migration | #861, #870, #878 (OPEN) | AUDIT-2026-12-14 B4 rows + pilot proof 3/3 on `ec125ef9` | #1440, #1441, #1450 | #861 boundary (validated-refusal) is the hard remainder; pilot header records extension plan |
| B5 | Useful grammar/diagnostic/GLR/compat boundaries, fallible extraction | Lexer refusal names authored file; downstream build rejects-then-recovers; fallible leaf transforms; **duplicate-root refusal macro (#1451, requeued after #1461) + tool companion (#1454, queued behind it): identical spanned diagnostic on both paths, red/green + full batteries green; bundled grammars stripped by `merged` #1461 (207 inert annotations, 0 additions, golden 15/15)** | Wider author-error experience guide (#1130: unknown-symbol `merged` #1456; tool companion queued); full-matrix closeout (#876: #1458 `merged`) | #1130, #876, #864 (OPEN) | AUDIT-2026-12-14 + #1451/#1454/#1456 proofs on `5d6fda04` lineage | #1434, #1456, #1458, #1461 | Refusals composed-requalifying in queue; unknown-symbol + matrix integrated |
| B6 | Scoped no-panic policy, bounded reliability evidence, intentional per-profile APIs, downstream compat | Malformed-GLR-table hardening (runtime path); **canonical-driver `try_rule` fail-closed (`merged` #1448); skewed grammar/table LHS index now `InvalidTable` (`merged` #1460, one reachable panic removed, full per-site triage in PR body)** | Blocking no-panic policy wiring + expired-exception disposition (#867); bounded generated/streaming replay (#1071/#879); per-profile API inventory + preserved-consumer upgrade (#871/#1072) | #867, #879, #871, #1072 (OPEN) | LANE-2026-12-14: #1448 7/7 edge + 234 lib + 44+4 driver; #1460 panic-first red → 27/27 + 258/258 lib + 212 result lines green | #1448, #1460 | #867 blocking wiring; #879 executed-replay half; #871/#1072 downstream proof |
| B7 | Working developer journeys and compiled recipes | Doctor probes (#1435/#1436: 12+15 tests green); config-DSL samples; recipes; **one-command checkout-built first-hour journey (`merged` #1459: init→build→test→parse→query→diagnostics→doctor, 1/1 in 469.70 s, exact-output receipt)** | Installed/package-first first-hour (#880); edit-break-recovery (#1138); upgrade of a preserved consumer (#1139); observed-task harnesses (#1140); cookbook compile (#882); wire #1459 into the product-proof path filter (fourth-wave lane) | #874, #1128, #1129, #1138, #1139, #1140, #882 (OPEN) | LANE-2026-12-14 (doctor; #1447 filed for the Windows gap) + #1459 journey receipt | #1435, #1436, #1459 | #880 installed binary; #1459 is checkout-built by design and says so twice |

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

- #1451 (duplicate-root diagnostic, #1130 B2/B5): `merged` on `955319ce`
  lineage. `locally qualified` + `reviewed` earlier: red 1/2 → green 3/3
  both profiles, neighbors green, on `ec125ef9`. Now requeued after #1461
  so the composed group exercises the stripped grammars; expected to be the
  first proof that the diagnostic and the bundled packs coexist.
- #1454 (tool-side duplicate-root refusal, #1130 companion): `merged`-pending
  queue entry behind #1451. `locally qualified` + `reviewed`: red 6/2 →
  green 180/0 lib + full integration batteries green on `5d6fda04`;
  wording verbatim-matched to #1451.
- #1445 (xtask multi-journal whole-run receipts, #1270): `merged`-pending
  queue entry. Third queue entry; both prior dequeues were procedural
  composition churn — clean `merge-tree` composition was proven twice, never
  a conflict. C3 consumes this evidence.
- #1452 (Windows cancellation proof, #1447 doctor residual): `merged`-pending
  queue entry. `locally qualified` + `reviewed` on a Windows console host
  (`ec125ef9`), 20/20; the headless-CI skip path is implemented but
  unexercised, so the Windows claim requires the merge-group job to show
  EXECUTION, not a legitimate skip.
- Post-merge proof still owed for every row above: the merge queue is
  admission + compositional qualification; it is not the "qualified on main"
  state. The next ledger revision should re-run the focused battery at the
  landed hash rather than inherit the queue's result.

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
