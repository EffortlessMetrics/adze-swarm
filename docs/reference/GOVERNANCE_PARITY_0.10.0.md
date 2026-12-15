# Governance parity audit — 0.10.0 current-v2

Status: audit receipt (advisory)
Owner: repo governance
Created: 2026-12-14
Base: `origin/main` 955319cee6dd3159ef0486c33ac1a19f6e405823
Linked issues: #853, #915, #916, #917, #918, #919, #920, #1029
Linked source-of-truth system: [SPEC_SYSTEM.md](SPEC_SYSTEM.md)
Linked operating model: [adze-swarm-operating-model.md](adze-swarm-operating-model.md)

The inventory and original receipts describe the base above. The
[support table recheck](#support-table-recheck) on 2026-12-15 supersedes
the earlier row counts for #919. The local wrapper now passes. CI parity
and retirement remain open.

## Claim boundary

This document records structural facts, file/line evidence and local command
receipts for the current-v2 governance migration. It does not execute product
proof, promote a support tier, authorize a release, change a workflow, relax
branch protection, or retire a checker. It does not make #920 eligible; it
records why #920 is still blocked and what each retirement action depends on.

## 1. Pinned tooling identity (#916)

| Fact | Value | Evidence |
| --- | --- | --- |
| Source repository | `https://github.com/EffortlessMetrics/cargo-allow.git` | `scripts/spec-system.sh:15` |
| Pinned revision | `0d7c1778b09bbdfeca9d5087acc69b46cbf83602` | `scripts/spec-system.sh:14` |
| Workspace version at that revision | `0.2.0` | `[workspace.package] version` in the pinned checkout |
| Built binary identity | `cargo-allow 0.2.0` | local `cargo-allow --version` |
| Build toolchain | `1.95.0` from `rust-toolchain.toml` | `scripts/spec-system.sh:36-42` |
| Publication state | source candidate; metadata names `published_version = "0.1.11"` and `candidate_version = "0.2.0"` | `crates/cargo-allow/Cargo.toml` in the pinned checkout |
| Checkout integrity gate | refuses a different revision, a dirty tree, or a non-root checkout | `scripts/spec-system.sh:26-32` |

Conclusion for #916: the repo's actual pin matches what `SPEC_SYSTEM.md`
assumes — cargo-allow `0.2.0` at `0d7c1778…`. Two qualifications belong in the
record:

1. The pin is a source SHA, not a published version. `cargo install cargo-allow`
   would not reproduce it, which is why the wrapper builds from source.
2. At this readback `0d7c1778…` was also the upstream repository HEAD. A moving
   upstream HEAD does not change this pin; only an edit to `scripts/spec-system.sh`
   would. There is no CI pin because no CI job invokes the profile (#919).

## 2. Enforcement inventory

| # | Enforcement point | Evidence | Trigger today | Posture |
| --- | --- | --- | --- | --- |
| E1 | `.adze/goals/active.toml` (live campaign file) | file exists; `status = "active"` at `.adze/goals/active.toml:1-5` | read by E2 | legacy, still present |
| E2 | `xtask check-active-goal` | `xtask/src/policy/active_goal.rs:18,77-80,242-261`; CLI at `xtask/src/main.rs:425-430,983-985` | `ci-policy.yml` `Source of Truth`, push to `main` + dispatch | blocking in the step |
| E3 | `.github/workflows/ci-policy.yml` step and receipts | `ci-policy.yml:3-6,63-116` | push to `main`, `workflow_dispatch` | no PR trigger |
| E4 | CI lane ledger entry for E3 | `policy/ci-lane-whitelist.toml:363-382` (proof obligation at `:377`, evidence at `:378`) | advisory whitelist lint | `blocking = false`; `review_after`/`expires` both past |
| E5 | Native doc-artifact registry | `policy/doc-artifacts.toml` (127 artifacts) | `check-doc-artifacts` in E3 (`ci-policy.yml:83-87`) | blocking in the step |
| E6 | Lossless import registry | `.allow/artifacts/doc-artifacts.toml` (127 artifacts, identical) | `scripts/spec_system_ledger.py:91-94` equality gate | blocking (local) |
| E7 | Derived current-v2 view | `.allow/artifacts/cargo-allow.toml` (88 artifacts) | `python3 scripts/spec_system_ledger.py` freshness gate | blocking (local) |
| E8 | Pinned cargo-allow profile | `.allow/profiles/spec-system.toml:3,10-16,21-30`; `.allow/config.toml:5-12` | `scripts/spec-system.sh:52-59` | advisory; local only |
| E9 | Bootstrap parity checker | `xtask/src/policy/spec_system.rs:20-22,108-179`; CLI at `xtask/src/main.rs:431-436,986-988` | none (local only) | blocking when invoked |
| E10 | Requirement block (one spec) | `docs/specs/ADZE-SPEC-0003-canonical-parse-document.md:94-117` | fixture test only | advisory |
| E11 | Implementation slices | none checked in; no `.allow/spec-system/slices/` | not adopted | #918 outstanding |
| E12 | Single-lane prose | `.adze/goals/active.toml:38-40,56-57`; docs listed below | human reading | contradictory |
| E13 | Agent/contributor instructions | `AGENTS.md:31-35`; `CLAUDE.md:8-9`; `CONTRIBUTING.md:14-16` | human reading | already issue-led; #1029 owns |

`AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md`, `plans/README.md`,
`docs/proposals/README.md`, `docs/adr/README.md`, `docs/README.md`,
`docs/reference/RELEASE_CANDIDATE_BUNDLE.md` and historical closeouts still
describe `.adze/goals/active.toml` as current operator state. `docs/specs/README.md`
and ADZE-SPEC-0012 are corrected in this slice, within this lane's file
ownership. The rest need their owning lane (#1029 or the artifact owner).

### Retained versus redundant at this readback

| Point | Status | The check that still runs |
| --- | --- | --- |
| E2/E3 active-goal structure | retained, not redundant | `check-active-goal --mode blocking` on push to `main`/dispatch |
| E5 native registry | retained; structurally redundant only for the 88 non-goal records | `check-doc-artifacts --mode blocking` on push to `main`/dispatch |
| E6/E7 native↔derived projection | retained, no cargo-allow equivalent | `python3 scripts/spec_system_ledger.py` (freshness + equality) |
| E8 cargo-allow graph | new, advisory | `scripts/spec-system.sh` locally; no CI job |
| E9 bootstrap parity | retained, local only | `check-spec-system --mode blocking` when invoked |
| E10 requirement block | retained, fixture-guarded | `python3 scripts/test_spec_system_ledger.py` |
| E11 slices | absent | none |

`check-doc-artifacts` cannot be retired before `check-active-goal` because 39
goal records live in the same 127-record registry that `check-active-goal`
depends on. Retiring either one without the goal-record cutover splits the
registry contract.

## 3. Structural parity table

Bespoke means the xtask/Python controls E5-E9. Cargo-allow means the pinned
`spec-system` profile over the derived view (E7/E8), whose implementation is in
`allow-policy/src/spec_system/{doc_artifacts,validate}.rs` at the pinned
revision.

| Enforcement point | Bespoke | Cargo-allow equivalent | Parity |
| --- | --- | --- | --- |
| Live goal root / `active_goal_required` | `check-spec-system` rejects `roots.goals`, any root path containing `goals`, and `active_goal_required` | pinned config parser rejects both for `generation = "current-v2"` | **yes** (cargo-allow is authoritative) |
| "Exactly one current task" | no code enforces it; only legacy prose | none by design; current-v2 has no goal root | **n/a — premise removed** (#919 says do not port) |
| Active-goal manifest structure | `check-active-goal`: required id/title/status/owner/created/objective, unique work-item ids, status vocabulary, blocked/complete reasons, referenced paths | none | **no — intentionally non-parity** |
| Registry TOML + ledger header | `check-doc-artifacts`: `schema_version`/`policy`/`owner`/`status` non-empty | ledger parse requires the same four, `deny_unknown_fields` | **yes** |
| Unique artifact ID | yes | yes | **yes** |
| Required per-artifact fields | id/kind/path/status/owner; warns on missing `milestone`/`source_of_truth_for` | id/kind/path/status/owner/created; rejects unknown fields | **partial** — derived view drops milestone/claims, so those warnings are native-only |
| Kind vocabulary | `proposal, spec, adr, plan, goal, handoff` | `proposal, spec, adr, implementation_plan, plan_item, active_goal, support_tier, policy_ledger, closeout, release_record` | **partial** — projection maps `plan` to `implementation_plan`/`closeout` and drops `goal`; `handoff` has no slot |
| Status vocabulary | `proposed, accepted, implemented, active, complete, superseded, paused` | `draft, proposed, accepted, active, done, superseded` | **partial** — `complete`/`implemented` map to `done`; `paused` is unrepresentable (no non-goal artifact is paused today) |
| Registered path exists | yes (all 127) | yes, and requires a regular file | **yes** (cargo-allow stricter) |
| Path safety (relative, no `..`, inside root) | no | yes | **no bespoke; cargo-allow stricter** |
| Artifact file contains its declared ID | no | yes | **no bespoke; cargo-allow stricter** |
| Kind/path prefix consistency | warning | error | **partial** — cargo-allow stricter, over 88 instead of 127 |
| Link target resolves | warning; path links tolerated | error, target kind checked, required edges enforced (accepted spec needs proposal/standalone reason; accepted ADR needs spec; closeout needs plan) | **partial/stricter** — only the first link per kind survives projection |
| Duplicate path | no | yes | **no bespoke; cargo-allow stricter** |
| Superseded replacement | no | yes (`superseded_by` required, must not be superseded) | **no bespoke; cargo-allow stricter** |
| Native↔derived freshness/equality | `scripts/spec_system_ledger.py:91-94,147-164` | none (reads one ledger) | **no — retain the Python control** |
| Mutable work-state keys | `check-spec-system` rejects forbidden keys | `deny_unknown_fields` rejects unknown Git/session/queue fields in the ledger and slice schemas | **yes** for the derived view |
| Requirement block schema | fixture test parses the block | block parser exists with the same schema | **yes** on shape |
| Requirement block graph exposure | fixture test only | `check`/`explain` do not expose requirements; requirement-ID `explain` fails | **no** |
| Slice schema and seam vocabulary | none checked in | parser and seam model exist under `.allow/spec-system/slices/` | **partial — available, not adopted** |
| Conflicting `owned_seams` finding | none | graph diagnostics cover forbidden/undeclared seams and duplicate ids; an explicit two-slice owned-seam conflict finding was not confirmed in the check path | **unverified** |
| CI execution and artifacts | E3 runs E2/E5 only | no CI job, no uploaded artifacts | **no** (#919 outstanding) |

Net result: for the 88-artifact non-goal graph, cargo-allow covers every
structural contract that `check-doc-artifacts` retains and is stricter on path
safety, in-file identity, duplicate paths, required edges and superseded
replacement. The bespoke controls are still required for (a) the 127-record
native registry and its 39 goal records, (b) native↔derived freshness, and
(c) the intentionally retired active-goal premise.

## 4. Observed receipts — 2026-12-14

Environment: worktree `H:/Code/Muse/adze-wt-w4-governance`, branch
`swarm/w4-governance-20261215` at 955319ce, `rustc 1.95.0`,
`cargo 1.95.0`, Python 3.13.18, Git for Windows 2.54.0.

| Command | Result |
| --- | --- |
| `cargo run -q --locked -p xtask -- check-doc-artifacts --mode blocking` | exit 0; `127 artifacts registered`; `all checks passed (0 warnings)` |
| `cargo run -q --locked -p xtask -- check-active-goal --mode blocking` | exit 0; 10 work items; complete 7, active 0, ready 1, blocked 2; `0 warnings` |
| `cargo run -q --locked -p xtask -- check-spec-system --mode blocking` | exit 0; `127 artifacts in parity view, 0 errors` |
| `python3 scripts/spec_system_ledger.py` | exit 0; `Verified 88 current artifacts against .allow/artifacts/doc-artifacts.toml` |
| `python3 scripts/test_spec_system_ledger.py` | exit 0; 9 tests OK with `TMP`/`TEMP` on a clean path |
| pinned build via `scripts/spec-system.sh` (git-bash, `ADZE_CARGO_ALLOW_SOURCE` at the pin) | cargo-allow built in 2m06s; `cargo-allow 0.2.0`; doctor/check/worklist ran |
| `cargo-allow doctor --profile spec-system` | advisory, readiness true; 88 artifacts, 226 links, **21** support-tier rows, 0 findings |
| `cargo-allow check --profile spec-system --mode audit` (json + markdown) | status `passed`; same counts; 0 findings; 0 work items |
| `cargo-allow worklist --profile spec-system --format json` | written; no work items |
| final wrapper verification (`scripts/spec-system.sh:59`) | **exit 1**: `ValueError: check did not read all 22 support rows` |
| `cargo-allow explain ADZE-SPEC-0003` | exit 0; artifact plus 6 links; **no requirement data** |
| `cargo-allow explain ADZE-SPEC-0003#canonical-parse-product` | exit 1: `no spec-system artifact` |

The single Python test failure seen on the first run was a Windows tempdir
cleanup error (`WinError 32`) in `test_stale_explain_is_rejected_before_fetch_or_execution`;
a clean rerun passed all 9 tests. It is an environment flake, not a failed
assertion.

### Support table recheck

The 21-row result above came from an addendum between the table and the
`Primitive CFG conformance` row. #1465 moved the row into the table. A
fresh Linux build at the same cargo-allow pin with Rust 1.95.0 exposed a
second problem on Adze `f5f39f91`. Both JSON reports said `passed` while
doctor reported `Ready: false`. The final wrapper guard caught the gap.

| Input to `scripts/spec-system.sh` | Support rows | Doctor finding | Wrapper exit |
| --- | ---: | --- | ---: |
| `f5f39f91` with the bold tier label | 0/22 | `unknown support-tier level **advisory**` | 1 |
| Plain `Advisory` with five cells | 0/22 | `support-tier claims row missing notes cell` | 1 |
| Plain `Advisory` with the claim in its own cell | 22/22 | None | 0 |
| Same six cells with prose reinserted before the last row | 21/22 | None | 1 |

The repaired [support map](../status/SUPPORT_TIERS.md) retains the original
commands, CI lane and limitations. Its claim covers only nullable, FIRST and
FOLLOW agreement on the 13 retained primitive CFG cases. The local check and
worklist each reported 89 current artifacts, 227 links, 22 support rows, zero
findings and zero work items. The native registry has 128 entries including
39 historical goals. The audit did not run the listed proof commands.

## 5. #917 normative requirement audit

What exists: one block in ADZE-SPEC-0003 with three accepted
`runtime_behavior` requirements (`canonical-parse-product`,
`parse-document-diagnostics`, `document-local-ids`).

Shape check against the pinned parser:

| Contract element | ADZE block | Pinned parser | Match |
| --- | --- | --- | --- |
| Fence info string | `toml cargo-allow-requirements` | same constant | yes |
| Exactly one block | one | rejects 0 or >1 | yes |
| `schema_version` | `"1.0"` | requires `"1.0"` | yes |
| Requirement fields | `id`, `generation`, `status`, `statement`, `claim_class` | same, `deny_unknown_fields` | yes |
| Local id | no `#`, non-empty | rejects empty/`#` | yes |
| Generation | 1 | must be > 0 | yes |
| Status | `accepted` | normative enum only; `implemented` rejected | yes |
| Claim class | `runtime_behavior` | only value in the pin | yes |
| Qualified identity | `ADZE-SPEC-0003#…` by convention | adapter derives `<document_id>#<local_id>` when the caller supplies the document id | partial |
| Graph exposure | not in `check`/`explain` | no requirement data in the doc-artifacts report | **no** |

Precise gap: the pin's bare `parse_requirement_blocks_at` requires YAML front
matter with `id:`; ADZE specs use a Markdown heading plus `Status:`/`Owner:`
lines. The adapter accepts an externally supplied document id, but
`check --profile spec-system` does not call it. So the #917 acceptance that
`check` and `explain <spec-or-requirement-id>` expose the graph is **not met**
at this revision. The `RequirementBlocks` fixture in
`scripts/test_spec_system_ledger.py` checks the exact block and statements
and verifies that no second spec carries one.

Also unmet at this readback: "at least one requirement is referenced by two
concurrent non-overlapping implementation slices" — no slices exist (#918).

## 6. #918 slice audit

- `.allow/spec-system/slices/` does not exist; no slice files, template or
  authoring guide is checked in.
- The pinned parser accepts `schema_version = "2.0"` slices with
  `source_issue`, `design_reference`, `change_class`, `requirement_delta`,
  `implementation_claim`, `evidence`, `support_claim`, `claim_boundary`,
  `non_goals`, `return_conditions` and owned/shared/forbidden seams.
- Mutable keys (`branch`, `basis`, unknown fields) are rejected by
  `deny_unknown_fields`; the pin's tests cover that.
- `SPEC_SYSTEM.md` already tells writers to carry scope/seam information in PR
  prose until the slice format lands, so the document and the tree agree.
- #918's "two pilot slices validate concurrently" and "conflicting
  `owned_seams` produce an actionable finding" are not demonstrated. The
  second additionally depends on a conflict diagnostic that this audit did not
  confirm in the pinned check path.

No spec-format change is proposed here. The existing ADZE artifact vocabulary
(`ADZE-SPEC-*`) stays authoritative; requirement/slice identities are qualified
by it rather than renamed.

## 7. #920 verdict — BLOCKED

Do not delete anything yet. The user-visible ordering (#920 last) and #920's own
dependency ("advisory parity from #919") are not satisfied, and safely retiring
any single point depends on files owned by another lane: Rust, workflows, the
CI lane ledger, `.allow/**`, `policy/**` or `AGENTS.md`/`CLAUDE.md`.

| Retirement action | Exact blocker | Owner |
| --- | --- | --- |
| Delete `.adze/goals/active.toml` | `check-active-goal` hard-fails when the file is unreadable (`active_goal.rs:77-80`), and `ci-policy.yml:91` runs it blocking on push to `main`. Deleting the file alone breaks the `Source of Truth` job. | xtask/governance lane (Rust) + CI lane |
| Remove the `check-active-goal` command | CLI and dispatch live in `xtask/src/main.rs:425-430,983-985`; implementation/tests in `xtask/src/policy/active_goal.rs`; module export in `xtask/src/policy.rs`. Rust source is outside this lane. | xtask lane |
| Remove the workflow step, receipt and step summary | `.github/workflows/ci-policy.yml:88-116` (step, upload path, summary). Workflow files are outside this lane. | CI lane (4/8) |
| Update the CI lane ledger | `policy/ci-lane-whitelist.toml:363-382` still records `check-active-goal` in `proof_obligation`/`evidence`. The ledger is CI-owned. | CI lane (4/8) |
| Remove 39 goal records and 73 `active.toml` link targets | Both `policy/doc-artifacts.toml` and `.allow/artifacts/doc-artifacts.toml` contain 39 `goal` artifacts and 73 `links_to` references to `.adze/goals/active.toml`. `check-spec-system` requires the two registries to stay identical, and `check-doc-artifacts` checks goal paths, so a partial edit fails. `.allow/**` and `policy/**` are outside this lane. | registry owner + this lane in a dedicated #920 cutover |
| Remove single-lane prose | `AGENTS.md`/`CLAUDE.md` are owned by #1029; `docs/proposals/README.md`, `docs/adr/README.md`, `plans/README.md`, `docs/README.md`, `docs/reference/RELEASE_CANDIDATE_BUNDLE.md` and historical closeouts are owned by their artifact lanes. | #1029 + artifact owners |
| Demonstrate advisory parity | The local support scan passes. CI still needs to run the pinned tool and retain its reports on success and failure. | #919 |

Additional sequencing facts:

- `check-doc-artifacts` would not hard-fail on a deleted `active.toml` (the file
  is not a registered artifact), but it would emit 73 missing-link warnings.
- Cargo-allow would not notice the deletion: goal records are excluded from the
  derived view by design (`scripts/spec_system_ledger.py:52-67`).
- The bespoke Python freshness gate must be retained after #920 unless
  cargo-allow learns to read the native registry directly. Retiring it with
  `check-doc-artifacts` would remove the only native↔derived equality check.

## 8. Shadow check specification

Run steps 1–5 on a clean tree. Record the actual counts at the tested revision
and compare both reports with the checked-in ledger. #919 still owns the
two clean shadow runs in CI before any #920 deletion.

```bash
# 1. Pin identity and clean checkout
git rev-parse HEAD HEAD^{tree}
git status --short
python3 scripts/spec_system_ledger.py
python3 scripts/test_spec_system_ledger.py

# 2. Full shadow run (pinned source, no ambient install)
scripts/spec-system.sh

# 3. Bootstrap parity guard
cargo run -q --locked -p xtask -- check-spec-system --mode blocking   # 0 errors

# 4. Inspect the two pinned reports produced by step 2
python3 - <<'PY'
import json
from pathlib import Path
for name in ("spec-system.json", "spec-system-worklist.json"):
    report = json.loads((Path("target/cargo-allow") / name).read_text(encoding="utf-8"))
    assert report["artifacts"]
    assert not any(a["path"].startswith(".adze/goals/") for a in report["artifacts"])
    print(name, report["summary"])
PY

# 5. No live goal mechanism in the current-v2 layout
python3 - <<'PY'
import tomllib
p = tomllib.load(open(".allow/profiles/spec-system.toml", "rb"))
assert p["generation"] == "current-v2"
assert "goals" not in p["roots"]
assert not p.get("requirements", {}).get("active_goal_required", False)
print("current-v2 profile has no goal root")
PY

# 6. Negative searches after retirement (expected: no hits outside history)
rg -n "active_goal_required|roots\\.goals" .allow
rg -n "check-active-goal" .github justfile scripts xtask policy
test ! -f .adze/goals/active.toml
```

Step 2 now passes locally. Step 6 applies only after #920 retires the legacy
machinery and is expected to find it until then.

## 9. Ordered retirement checklist (after #919 parity)

1. Local support coverage is restored. Keep the contiguous six-column table
   and recheck both reports in §8.
2. Add the cargo-allow job/recipe, artifact upload and pinned identity log
   (#919). Keep it advisory/shadow until two clean runs.
3. Land a single #920 cutover that, in one change: removes the `goal` records
   and `active.toml` link targets from both registries, regenerates the derived
   view, deletes `.adze/goals/active.toml`, removes the xtask command/module/
   tests, removes the workflow step/receipt/summary, and updates the lane ledger.
   The registries and the checker must change together or the blocking job
   fails.
4. Replace remaining "active goal/operator state" prose with issue + accepted
   requirement + PR-slice language (#1029 and artifact owners).
5. Re-run §8 and record the landed head, counts, exit codes and the absent-file
   check. Keep the historical goal archives under `.allow/imports/` or a
   clearly historical location; never reintroduce a singleton.

## 10. Proposed instruction changes (not edited here)

`AGENTS.md` and `CLAUDE.md` are owned by #1029. The current text is already
issue-led and no longer claims a singleton; the remaining improvement is to stop
describing `.adze/goals` as a live artifact and to point at this audit for the
retirement state.

Proposed `AGENTS.md` replacement for lines 31-35:

```text
There is no authoritative repository-global active task and no checked-in
active-goal file. GitHub issues/PRs, accepted requirements and PR-local slices
identify work; owned/shared/forbidden seams prevent overlap. The legacy
`.adze/goals/` archives are historical evidence only and cannot authorize work,
mutation, proof, support or release. #920 owns their removal after #919 proves
parity; see docs/reference/GOVERNANCE_PARITY_0.10.0.md. Do not fabricate a
replacement singleton or bypass a check that is still enforced.
```

Proposed `CLAUDE.md` replacement for lines 6-9:

```text
Use focused red/green/refactor cycles and the selected accepted spec. Current
issues/PRs identify the next eligible work; there is no singleton active-goal
file and no session-percentage queue. Follow SPEC_SYSTEM.md, the operating model
and docs/reference/GOVERNANCE_PARITY_0.10.0.md for the legacy retirement state.
```

Other proposed edits outside this lane: `docs/proposals/README.md:27`,
`docs/adr/README.md:24`, `plans/README.md:26`, `docs/README.md:87`,
`docs/reference/RELEASE_CANDIDATE_BUNDLE.md:8` and the historical closeouts that
list `check-active-goal` as a live command. Label them historical or point at
this audit; do not silently rewrite landed receipts.

## 11. Recheck commands

```bash
python3 scripts/spec_system_ledger.py
python3 scripts/test_spec_system_ledger.py
scripts/spec-system.sh
cargo run -q --locked -p xtask -- check-doc-artifacts --mode blocking
cargo run -q --locked -p xtask -- check-active-goal --mode blocking
cargo run -q --locked -p xtask -- check-spec-system --mode blocking
scripts/spec-system.sh explain ADZE-SPEC-0003
git diff --check
```

Record the full command, source head, feature/profile, exit status and the
actual parsed/selected counts. An advisory exit alone is not parity evidence.
