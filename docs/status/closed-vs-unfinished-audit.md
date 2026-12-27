# Closed-vs-unfinished audit — #1066 #1058 #1187 #1065 #880 #853

> This audit describes issue states on 2026-11-29 and is kept as a record.
> Some of these issues have been reopened or closed since. For the current
> status, see the [objective audit](PRODUCT_OBJECTIVE_AUDIT.md).

Audit date: 2026-11-29. Base: `origin/main` `d2791474733d8202fe74e2aee01c6a4903371f20`.
Method: closure event + closing PR body vs latest substantive issue record vs
source/tests on main. GitHub read-only; no issue was reopened or commented on.

## Reconciliation table

| Issue | GitHub state | Closure mechanism | Latest substantive record says | Source/tests on main | Verdict |
|---|---|---|---|---|---|
| #1066 runner protocol/custody | CLOSED 2026-11-19T16:55:25Z | PR #1280 merged `b3ff0f4a`, `closingIssuesReferences=[1066]` | Issue body 2026-11-03: "This outcome remains open", 7 unchecked; #1160/#1067 cache, descendant-empty custody, warden unfinished | PR #1280 body: "This does not close #1066, prove custody on Linux, or qualify an installed release". #1160 OPEN, #1067/#1268/#1269 OPEN; no `OwnedCleanupReceipt`/`build_key` on main | **Unsupported closure — reopen** |
| #1058 compiled selection/receipts | CLOSED 2026-11-19T16:53:33Z | PR #1272 merged `f134e584`, `closingIssuesReferences=[1058]` | Issue comments to 2026-11-04: full parent remains; 10 unchecked | PR #1272 body: "#1058 stays open for one typed command/inventory authority, candidate-bound compiled IDs/ignored state, and source-bound execution receipts… it does not close #1058". PR #1273: "#1058 stays open". Later #1271/#1275/#1279 are bounded slices, none claims full closure | **Unsupported closure — reopen** |
| #1187 canonical field origins | CLOSED 2026-11-03T22:04:37Z | PR #1258 merged `e662e83f`, `closingIssuesReferences=[1187]` | Issue body/comments 2026-11-03–04: "This outcome remains open / #1187 remains open"; only baseline prerequisite landed, repeated-field failure diagnosed | PR #1258 scope: lowercase `[a-z]` lexer fix + 3 physical-baseline children. Issue itself lists remaining: Target/Empty/Visit occurrence programs, producer origins, strict descent, FieldProjectionV2/DescriptorV3, query/ts-compat, recovery extras, whole-document strict acceptance. No later `origin/main` commit mentions #1187 | **Unsupported closure — reopen** (baseline slice correctly landed) |
| #1065 package-first receipts | OPEN | — | 2026-11-04: #1264 landed as assumption proof; #1270 created for journal wiring; "does not qualify full graph/starter" | #1270 issue OPEN; PR #1277 bounded Linux slice: "Install and init still need shared #1066 adapter; exact installed 12-crate journey remains open"; #1291 only records file observations | Correctly open — gate unmet |
| #880 package-first starter Linux/Windows | OPEN | — | 2026-11-04: "This is not this issue's full selected Adze package-first journey"; 16 unchecked | Same #1277/#1065 evidence; `package_first_qualified=false` per fixture audit | Correctly open — gate unmet |
| #853 0.10.0 freeze roadmap | OPEN | — | 2026-11-04: "Full #853 remains open; no #325 publication authorization"; 20 unchecked | Depends on #1065/#880 above plus reopened #1066/#1058/#1187 residuals | Correctly open — gate unmet |

## Focused test evidence (main, this audit)

`cargo test --locked -p xtask --test support_tier_proof_commands test_shared_flag_table_agrees_with_executed_runner -- --exact --nocapture`
→ `1 passed; 0 failed; 0 ignored; 14 filtered out`. This proves only the
#1272 flag-table slice landed; it does not satisfy #1058's residual authority.

## Corrected status (draft, not posted)

The three closures above were keyword auto-closures from bounded PRs whose
own bodies disclaim closing the parent. Reopen #1066, #1058, #1187 and credit
the landed slices (#1280, #1272/#1271/#1273/#1275/#1279, #1258) as partial.
#1065, #880, #853 remain open correctly.

## GitHub comments the parent should post (one per reopened issue)

- On #1066, #1058, #1187 respectively:
  "Reopening: closed by keyword auto-close from a bounded PR (#1280 / #1272 /
  #1258) whose body explicitly states it does not close this issue. Landed
  slice credited; residual acceptance in the issue body remains unfinished.
  Audit: docs/status/closed-vs-unfinished-audit.md on swarm/audit-closed at
  d2791474."

No public-repo (EffortlessMetrics/adze) mutation; #325 Option B audit-only.

## Adversarial recheck correction

The #1187 row should read: no commit on origin/main after closing commit e662e83f mentions #1187 (that commit itself does). All other verdicts re-verified 2026-11-29 via gh bodies and source on d2791474; see GATE_853_MAP.md recheck section.

