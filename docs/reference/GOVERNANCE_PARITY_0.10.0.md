# Governance parity audit — 0.10.0 current-v2

Status: audit receipt (advisory)
Owner: repo governance
Created: 2026-12-14
Base: `origin/main` 955319cee6dd3159ef0486c33ac1a19f6e405823
Linked issues: #853, #915, #916, #917, #918, #919, #920, #1029
Linked source-of-truth system: [SPEC_SYSTEM.md](SPEC_SYSTEM.md)
Linked operating model: [adze-swarm-operating-model.md](adze-swarm-operating-model.md)

## Current comparison and retirement criteria

The numbered sections below record the December 14 audit at its stated
source. The support inventory, requirement compiler and CI wiring have since
changed. Use a [fresh advisory comparison](SPEC_SYSTEM.md#review-the-advisory-comparison)
for the commit under review. On the December 24 source containing the
#919 collector, the native ledger has 128 records and 717 distinct directed
link pairs. Excluding 39 goal records leaves 89 current artifacts. The
pinned tool reads 227 named links across 225 pairs and 22 support rows.
There are 492 native-only pairs and no pinned-only pairs on this input.
The [#920 cutover](#920-cutover-record) removed 73 of those native pairs.
The machine report enumerates those differences. Counts can change.

The one-link-per-kind projection retains the first eligible link. Additional
links, original lifecycle terms, milestones and `source_of_truth_for` stay
with the native ledger. The ledger checker also enforces native file and
header rules. The requirement graph adds generation, evidence-state and
seam validation. Its worklist can include unimplemented requirements on a
clean scan. The retired active-goal check has no equivalent in the new graph.

For a future change to blocking enforcement under #919, require all of the
following before moving each structural check.

- Compare clean main and an independent manual run at identified revisions.
  Require complete inventories, matching audit and worklist counts, the
  expected pin, the same graph snapshot across outputs and no unexplained
  differences. Include concurrent slices for one requirement.
- Rehearse at least one invalid input per promoted rule. Retain its named
  repair, nonzero exit, and the successful replay after correction. Cover a
  missing tool and partial reports separately. A missing receipt cannot
  establish parity.
- Keep lifecycle, claim completeness, support proof and freshness judgments
  advisory. Promote only deterministic schema, identity, link, generation,
  reference, claim-transition and ownership checks with passing controls.
- Retain each uncovered native rule or move it explicitly to another
  tested checker. Verify the hosted upload before retiring any owner.
  #920 removed the active-goal check and its live manifest together without
  imposing a single-issue rule on the new graph.

The advisory comparison has no authority to retire an existing check.

## #919 enforcement record

On 2026-12-27 the rehearsed structural rules, except overlapping seams,
became blocking in the `Source of Truth` job. The evidence for each criterion above:

| Criterion | Evidence |
| --- | --- |
| Clean comparisons at identified revisions | Ten consecutive completed `Source of Truth` jobs on main, from [3e16c24a](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52085667776) to [05ac6093](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52110112001), reported `observed` with 0 graph findings. The slice count grew from 109 to 117 across them. One more run in that range was cancelled and is not counted. The next five completed runs were clean too. From [c4661dca](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52120095772) on, runs reported two `seam_overlap` findings and nothing else. |
| Rules fail and clear | The same ten jobs reported `rehearsed` for all 13 cases. |
| Missing tool and partial reports | The rehearsal records an absent tool. The enforcement step fails on a missing, partial or foreign comparison and has a test for each. |
| Judgments stay advisory | The step blocks only on codes that have a rehearsal case. It prints every other finding. |
| Low noise | Not met for `seam_overlap`, so it stays advisory. The findings above came from two changes that each passed review. A pull request check has to report overlaps first. |
| Uncovered native rules keep an owner | See below. |

`check-doc-artifacts` is not retired. It stays blocking and owns what the
pinned tool does not read: the 39 historical goal records, links beyond the
first per kind, original lifecycle terms, milestones and
`source_of_truth_for`. `check-spec-system` and `spec_system_ledger.py` own
the equality of the native registry, its import and the derived view. The
overlap on IDs and paths is deliberate, since each check reads a different
file. Moving that contract needs a pinned tool that reads the native
registry.

The profile stays `advisory` and the wrapper keeps `--mode audit`. Setting
the profile to blocking would promote every eligible pinned rule at once,
including codes without a rehearsal case.

## #920 cutover record

Sections 2, 7, 8 and 9 below describe the December 14 source, where the
active-goal file and its checker still existed. This section records
their removal. `check-doc-artifacts` and the registry freshness control
are unchanged and stay enforced under the criteria above.

The cutover followed two clean comparisons with the same pin. They agree
on the artifact, link, support-row and requirement counts. The [hosted run](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/51606619656/job/159508677736)
observed protected main at `f1cdf2df`. An independent local run observed
`4f956360` (tree `14e1ba50`). Both exited 0 for the native and pinned
commands with 0 findings. The hosted run read 47 slices and the later
local run read 53. Neither comparison covers the removed check, which had no
counterpart by design.

| Point | Change |
| --- | --- |
| E1 live file | `.adze/goals/active.toml` is deleted. Its final content is kept as `.adze/goals/adze-0.10-core-product-completion.toml` with a historical header and `superseded` status. |
| E2 checker | The `check-active-goal` command, module and tests are removed. |
| E3 and E4 job and lane | The step, its receipt and summary are removed from `Source of Truth`. The lane entry names the remaining checks. |
| E5 and E6 registries | Both keep all 128 records, including 39 historical goals. The 73 link targets to the deleted file are removed and one goal status changed. No other field changed. |
| E9 bootstrap guard | `check-spec-system` rejects `active.toml` under `.adze/goals` and `.allow/goals`. It now runs as a blocking step in `Source of Truth` with its own receipt. |
| E12 and E13 prose | Agent, contributor, proposal, ADR, plan and release-bundle guidance selects work by issue, requirement and slice. Completed plans and closeouts keep their original text as history. |

Local receipts for the cutover commit `875715e9` (tree `1f415730`), Rust
1.95.0, Linux:

| Command | Result |
| --- | --- |
| `cargo run -q --locked -p xtask -- check-doc-artifacts --mode blocking` | exit 0; 128 artifacts; 0 warnings |
| `cargo run -q --locked -p xtask -- check-spec-system --mode blocking` | exit 0; 128 artifacts in parity view; 0 errors |
| `cargo test -q --locked -p xtask --bin xtask spec_system` | exit 0; 9 passed, including the live-file rejection in both layouts |
| `cargo test -q --locked -p xtask --test ci_plan_git` | exit 0; 11 passed |
| `python3 -B scripts/test_spec_system_ledger.py`, `test_spec_graph.py`, `test_review_spec_system.py` | exit 0; 11, 15 and 8 tests |
| `python3 -B scripts/review_spec_system.py` | exit 0; `observed`; 89 current artifacts, 22 support rows, 0 findings, 26 requirements, 54 slices, 26 work items |

The comparison on that commit reported 644 native link pairs, 419 of them
native only, and no pinned-only pair. The full `cargo test -p xtask` run
was stopped inside the package-wide execution tests after 12 of its test
binaries passed with 451 tests. Those tests do not read the goal files.
A hosted `Source of Truth` run on the landed commit is still outstanding.

A draft slice that claimed four files already owned by the #919 slice
produced four `seam_overlap` findings and a nonzero exit. Declaring the
joint files shared in both slices cleared them. The #919 and #920 slices
now validate together with the 52 others.

## Rule rehearsal record

The criteria above ask for one rehearsed invalid input per promoted rule.
[The rehearsal](SPEC_SYSTEM.md#rehearse-the-candidate-blocking-rules)
exercises 13 cases across the ten proposed rules in #919. An earlier local
run on source tree `7b96b769` with pin `0d7c1778` observed eight pinned
process failures. It inferred the five graph statuses from findings and
could accept a replay without a report. Use a fresh receipt from the
corrected collector for process and replay evidence.

| Rule | Check | Finding |
| --- | --- | --- |
| Invalid profile syntax | pinned | `profile_config_parse_failure` |
| Invalid ledger syntax | pinned | `doc_artifact_ledger_parse_failure` |
| Duplicate artifact ID | pinned | `duplicate_id` |
| Registered path missing | pinned | `artifact_file_missing` |
| Invalid kind, invalid status | pinned | `invalid_artifact_kind_or_status` |
| Unknown linked ID | pinned | `unknown_link_target` |
| File missing its declared ID | pinned | `artifact_id_not_in_file` |
| Invalid requirement schema | graph | `invalid_requirement_block` |
| Invalid slice schema | graph | `invalid_slice` |
| Unknown requirement reference | graph | `unknown_requirement` |
| Unsupported claim transition | graph | `support_promotion_without_closure` |
| Conflicting owned seams | graph | `seam_overlap` |

These limits apply before any promotion. The pinned tool enforces only
through the profile mode. An explicit `--mode audit`, which the wrapper
passes, forces a report-only run, so promotion through the tool needs a profile and
wrapper change. That mode covers every blocking-eligible finding together, so
the tool cannot promote the pinned rules one at a time. The
[enforcement step](#919-enforcement-record) reads the report instead. With an unreadable profile
the tool reports the default mode and still exits nonzero. The pinned
cases edit the derived view directly. In the real flow the registry
freshness control rejects such an edit first, which is one reason to keep
that control. A hosted rehearsal on main is still outstanding.

## Claim boundary

This document records structural facts, file/line evidence and local command
receipts for the current-v2 governance migration. It does not execute product
proof, promote a support tier, authorize a release or relax branch
protection. The numbered sections record why #920 was blocked on December 14
and what each retirement action depended on. The cutover record above
describes the later change.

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

### The live coverage failure

`docs/status/SUPPORT_TIERS.md` has 22 data rows, but the last one
(`Primitive CFG conformance`, line 74) is separated from the main table by the
node-types and CLI addenda (lines 70-72). The pinned scanner reads one
contiguous table and reports 21 rows; the wrapper's guard counts 22 and fails
by design. The row was added on 2026-12-13 by `b8b047ff8`.

Consequence: `scripts/spec-system.sh` is red on `origin/main`, so there is no
green local spec-system receipt for #919 even though the graph itself has zero
findings. The fix is to restore table contiguity in the claim-owning document
or to change the scanner/guard contract; both are outside this lane.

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
at this revision, and the block is guarded only by
`scripts/test_spec_system_ledger.py:140-199`. That guard is correct as far as it
goes: it asserts the exact block, the exact statements and that no second spec
carries one.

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
| Demonstrate advisory parity | No CI job invokes cargo-allow; no workflow uploads its artifacts; the local wrapper currently exits 1 on the support-row guard. | #919 |

Additional sequencing facts:

- `check-doc-artifacts` would not hard-fail on a deleted `active.toml` (the file
  is not a registered artifact), but it would emit 73 missing-link warnings.
- Cargo-allow would not notice the deletion: goal records are excluded from the
  derived view by design (`scripts/spec_system_ledger.py:52-67`).
- The bespoke Python freshness gate must be retained after #920 unless
  cargo-allow learns to read the native registry directly. Retiring it with
  `check-doc-artifacts` would remove the only native↔derived equality check.

## 8. Shadow check specification

The parity control is needed but cannot be implemented in this lane: a script
would touch `scripts/**`, and a checker would touch Rust. Until #919 installs
it in CI, run this sequence on a clean tree and require all of it to pass twice
before any #920 deletion:

```bash
# 1. Pin identity and clean checkout
git rev-parse HEAD
python3 scripts/spec_system_ledger.py                 # exit 0; 88 current artifacts

# 2. Full shadow run (pinned source, no ambient install)
scripts/spec-system.sh                                # exit 0
#    doctor: artifacts 88, links 226, support rows 22, findings 0
#    final line: check scanned 88 current artifacts, 226 links and 22 support rows
#                worklist scanned 88 current artifacts, 226 links and 22 support rows

# 3. Bootstrap parity guard
cargo run -q --locked -p xtask -- check-spec-system --mode blocking   # 0 errors

# 4. Legacy graph is excluded from the current view
cargo-allow check --profile spec-system --mode audit --format json \
  --output target/cargo-allow/spec-system.json
python -c "import json;d=json.load(open('target/cargo-allow/spec-system.json'));print([a['id'] for a in d['artifacts'] if a['path'].startswith('.adze/goals')])"
#    expected: []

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

Step 2 currently fails at the final guard; steps 1, 3, 4 and 5 pass. Step 6 is
the post-retirement assertion and must stay red until #920 actually runs.

## 9. Ordered retirement checklist (after #919 parity)

1. Make the support-tier table contiguous (or renegotiate the guard) so step 2
   of §8 is green on a clean tree. Owner: claim document's lane.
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
cargo-allow explain ADZE-SPEC-0003 --profile spec-system --format json
git diff --check
```

Record the full command, source head, feature/profile, exit status and the
actual parsed/selected counts. An advisory exit alone is not parity evidence.
