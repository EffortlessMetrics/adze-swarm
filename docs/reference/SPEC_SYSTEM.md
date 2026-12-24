# Repo source-of-truth system

The current-v2 direction is tracked in #915–#920. #853 holds product execution;
#1029 repairs operational guidance. This file separates authority, live work,
implementation scope, execution evidence and public claims.

## Artifact roles

| Artifact | Owns | Does not own |
| --- | --- | --- |
| Roadmap / #853 | Product endpoint, priorities, dependencies | A repository-wide active-work lock |
| GitHub issues and PRs | Live coordination, findings, ownership, blockers | Proof merely because a checkbox or PR is closed |
| Proposal | Problem, users, alternatives, rationale | Accepted behavior until ratified |
| Accepted ADZE requirements / specs | Normative behavior and acceptance | Worker scheduling or current PR state |
| ADR | Accepted durable decision and consequences | Automatic acceptance of a new proposal |
| Plan / PR-local slice | Sequence, requirement deltas, owned/shared/forbidden seams | Another canonical parser/schema or global task queue |
| Receipts | Exact executed work, source/configuration and outcomes | Stronger claims than the run supports |
| Support tiers | Public claims, limitations, proof and promotion criteria | Work selection or silent feature promotion |
| Policy ledgers | Reviewed exceptions, owners, coverage and expiry | Automatic approval of generated baselines |

```text
issue + accepted requirements/decisions
 -> PR-local slice + implementation
 -> local proof + review/repair
 -> integration qualification + protected landing
 -> acceptance reconciliation
```

There is no authoritative repository-global active task. Many independent lanes
may operate concurrently. One coherent semantic work item per PR is a review
boundary, not a one-PR-at-a-time scheduling rule.

## Before and during implementation

Read `AGENTS.md`, the operating model, the current issue/related PRs, and linked
accepted specs/ADRs. Inspect the current source and worktree state. Refresh the
queue before starting a writer or opening a PR:

```bash
gh pr list --repo EffortlessMetrics/adze-swarm --state open
```

Choose an eligible bounded slice from the selected product campaign. Record:

- the behavior to establish and the independent acceptance oracle;
- owned, shared and forbidden files/interfaces, plus existing PR dependencies;
- focused proof commands and feature profiles, cost and rollback;
- support-tier impact and explicit non-claims.

Use the existing owning PR rather than duplicating it. Coordinate shared seams
and isolate writer worktrees. A research task has a named question/output;
waiting CI or a slow baseline is not a reason to idle independent lanes.

Specs define behavior; plans and PR slices define sequencing. Preserve proposal,
spec and ADR distinctions. A needed decision packet can be prepared without
claiming its recommendation has been accepted. Runtime changes cite their actual
accepted behavior owner; issue prose does not overrule a conflicting accepted ADR.

### Scope a change with an implementation slice

For a behavior change, find the issue and a [qualified requirement](#selected-010-requirements).
Reuse a matching slice or copy the [template](../templates/implementation-slice.toml)
to `.allow/spec-system/slices/adze-<issue>-<slug>-v1.toml`. The template uses
real example values. Replace its identity, paths and obligations before
running the checker. Reference the slice in the PR. A spelling, formatting
or link fix that changes no contract can describe its scope in the PR alone.
Use `spec_or_policy_change` for a slice that changes only a contract or
policy and `behavior_change` for implementation work.

1. Match `source_issue` to the number in `id`. Give the slice a generation,
   a bounded claim, explicit exclusions and conditions for revisiting it.
   Link each `requirement_delta` to an accepted ID and its exact generation.
   Use one of those IDs as `design_reference`. A change in a requirement's
   meaning calls for reviewing every dependent slice.
2. Use repository-relative file or directory names with forward slashes.
   An owned path includes its descendants. Declare a shared interface as
   shared in both slices and coordinate the edits and combined tests.
   A forbidden path marks what this slice must leave alone. It can belong
   to another slice. Avoid globs, symlinks, dot components and overlapping
   declarations inside a slice.
3. Compare the actual diff with the paths. The checker detects conflicting
   declarations, including case variants and parent directories. It does
   not decide whether every changed line belongs to the work. Record that
   judgment in review. Keep branch, worker, queue and CI state in GitHub.
4. Run the checks below. Inspect repair findings before counting obligations.
   An unreferenced requirement can remain outstanding. Two slices can link
   the same requirement without owning the same files.

For example, [query captures](../../.allow/spec-system/slices/adze-870-query-captures-v1.toml)
and [typed diagnostics](../../.allow/spec-system/slices/adze-875-typed-diagnostics-v1.toml)
both depend on `ADZE-SPEC-0003#canonical-parse-product`. Their tests live in
different files. Both use the document and runtime interfaces. The following
commands should return both slice IDs for the requirement, then only the
query slice and its requirements.

```bash
scripts/spec-system.sh explain 'ADZE-SPEC-0003#canonical-parse-product'
scripts/spec-system.sh explain adze.slice.870.query-captures.v1
```

**Closeout.** The pilot accepts only `outstanding` implementation and evidence
with `unchanged` support. The pinned library checks the presence of a receipt
reference but cannot confirm its contents. Record landed behavior in the
owning issue or closeout, attach verified execution evidence for the actual
source and configuration, then review any support change separately against
the [support ledger](../status/SUPPORT_TIERS.md). A support promotion needs
all three decisions. Do not encode completion or promotion in a slice until
a checker can validate those claims. When the scope closes, link the
reviewed closeout and remove the pilot in a follow-up. Keep the requirement
in its owning spec. New work can then reuse the paths.

## Current-v2 bootstrap (#916)

Use [cargo-allow 0.2.0 at 0d7c1778b09bbdfeca9d5087acc69b46cbf83602](https://github.com/EffortlessMetrics/cargo-allow/tree/0d7c1778b09bbdfeca9d5087acc69b46cbf83602).
The revision is pinned in `scripts/spec-system.sh` (the `revision=` assignment);
the pinned
checkout's `[workspace.package] version` is `0.2.0` and the built binary reports
`cargo-allow 0.2.0`. That revision is an unpublished source candidate, not a
crates.io release the script could install by version.

The local entry point requires Bash, Git, Python 3.11+ and the Rust toolchain in
`rust-toolchain.toml`. Run from the repository root. The Source of Truth
job in CI Policy runs the [advisory comparison](#review-the-advisory-comparison)
on pushes to main and on manual dispatch. It uses this same source pin.

```bash
python3 scripts/test_spec_system_ledger.py
scripts/spec-system.sh
scripts/spec-system.sh explain ADZE-SPEC-0011
python3 scripts/test_spec_graph.py
python3 -B scripts/test_review_spec_system.py
python3 -B scripts/review_spec_system.py
cargo run -q --locked -p xtask -- check-doc-artifacts --mode blocking
cargo run -q --locked -p xtask -- check-active-goal --mode blocking
cargo run -q --locked -p xtask -- check-spec-system --mode blocking
```

The native controls run independently of `scripts/spec-system.sh`.
The job retains the existing blocking `check-doc-artifacts` and
`check-active-goal` commands. The additional `check-spec-system` command
remains a local check.

The script fetches the fixed revision into `target/cargo-allow/` and builds
the binary with `cargo build --locked -p cargo-allow --bin cargo-allow`.
To reuse a clean local checkout at that revision, set
`ADZE_CARGO_ALLOW_SOURCE` to its absolute path. The script refuses a
different revision or an edited checkout. A first build needs Git access
and the pinned dependencies. It never uses a floating installed tool.

The script runs the following operations with the pinned binary. Read
`doctor.txt`, `spec-system.json`, `spec-system.md` and
`spec-system-worklist.json` under `target/cargo-allow/`. An advisory exit
alone cannot establish that any records were parsed. The wrapper checks
the returned artifact identities and the support table count.

Keep the [feature-to-proof map](../status/SUPPORT_TIERS.md#feature-to-proof-map)
in one contiguous table. Use a plain tier name such as `Advisory` and fill
all six cells, including the claim and limitations. Put prose after the last
row. The pinned reader stops at a paragraph and rejects a malformed row even
when the table looks readable in Markdown.

Run `python3 scripts/test_spec_system_ledger.py` for an offline format check.
Then run `scripts/spec-system.sh` and check that both `check` and `worklist`
read every row. For a mismatch, inspect the reported finding in
`target/cargo-allow/spec-system.json` or `spec-system-worklist.json`.
The [governance audit](GOVERNANCE_PARITY_0.10.0.md) records the earlier
partial scan and the remaining #919 and #920 requirements.

```bash
cargo-allow doctor --profile spec-system
cargo-allow check --profile spec-system --mode audit --format json --output target/cargo-allow/spec-system.json
cargo-allow check --profile spec-system --mode audit --format markdown --output target/cargo-allow/spec-system.md
cargo-allow worklist --profile spec-system --format json --output target/cargo-allow/spec-system-worklist.json
```

The [retained preview](../../.allow/imports/spec-system-init-preview.txt)
is stdout from `cargo-allow init --profile spec-system --dry-run` at this
revision in an empty temporary directory on 2026-12-12. It exited 0 and
wrote no files. The repository has adopted the layout with Adze-specific
[templates](../templates/) and a current-v2 profile. Preserve the existing
profile when updating the tool.

### Read the two graph reports

The standalone pinned command checks Adze's artifact ledger and support
table. It does not discover Adze requirements or implementation slices.
The wrapper also links a small [adapter](../../scripts/spec_graph.rs) to
the `allow_policy` library and the matching `serde_json` from that same
locked build. The library parses each declaration, compiles the graph and
checks promotion conditions. Adze supplies registered spec identities and
checks path ownership, requirement links and the pilot claim limits.

The adapter reads the working tree, including uncommitted edits. Under
`target/cargo-allow/`, `spec-graph.json` records the inputs, content digests,
declarations, edges and findings. `spec-graph-worklist.json` contains
repairs if validation failed. Otherwise it distinguishes requirements with
outstanding implementation from those without a slice. A clean graph can
have open work. The digest identifies these inputs only. For a receipt,
also record the clean source commit and tree.

Use `scripts/spec-system.sh explain ADZE-SPEC-0003` to inspect the original
artifact fields and the attached `spec_graph`. For qualified requirements
and slice IDs the wrapper returns the relevant declarations directly.
A failure in either inventory makes the full check fail even if the other
report is complete. If bootstrap fails, check the command status and logs
before reading output. The graph does not execute runtime proof commands.

### Review the advisory comparison

Run `python3 -B scripts/review_spec_system.py` in a clean checkout, or
download the **spec-system-review** artifact from the Source of Truth job.
The local command prints a fresh directory under `target/`. Use `--out`
with an existing empty directory to choose its location. Run one writer
per checkout because the wrapper also refreshes `target/cargo-allow/`.

1. Read `review.md` for the commit, tree, pin, observed tool version and
   both exit codes. `observed` requires clean source, a complete comparison
   and no outstanding checker findings. The doctor must report a ready
   spec-system profile at this checkout. Both graph files must match a fresh
   inspection with the same pinned adapter, including the documents,
   diagnostics and individual work items. Outstanding product work is allowed.
2. For `review`, read `review-worklist.json`, `native.log` and
   `spec-system.log`. The collector reruns the native ledger command
   independently, even when the legacy workflow steps already ran.
   The local command returns nonzero when the comparison needs attention.
   CI continues past this advisory result and attempts the upload on failure.
3. Inspect `review.json` for every goal ID excluded from the current view
   and each directed link pair unique to either inventory. Several named
   relationship fields can connect the same two artifacts.
4. Inspect `doctor.txt`, the Markdown audit, both JSON reports and their
   two worklists for the original findings. Only fresh outputs are copied.
   A bootstrap failure can leave some or all six unavailable. The collector
   names the missing reports and preserves the command logs. A terminated
   runner or absent upload leaves qualification outstanding.

Review the [parity criteria](GOVERNANCE_PARITY_0.10.0.md#current-comparison-and-retirement-criteria)
before changing either gate. No artifact here runs product proof.

### Registering an artifact

1. Update the native `policy/doc-artifacts.toml` registry and its lossless
   import `.allow/artifacts/doc-artifacts.toml` together. Keep historical IDs
   stable. Include the ID and creation date in the document itself.
2. Run `python3 scripts/spec_system_ledger.py --write` and review the diff to
   `.allow/artifacts/cargo-allow.toml`. Both the profile and federation
   registry select this derived file. The pinned dialect has one link slot
   per kind. The view takes the first matching link in registry order, maps
   completed and implemented statuses to `done`, and distinguishes closeouts
   from implementation plans. The native registry retains all links,
   milestones, owners, claims and original statuses.
3. Run the checks above. The profile is advisory. Review every finding and
   repair item. The existing xtask controls stay enforced pending verified
   parity and the #920 cutover. `check-doc-artifacts` validates the native
   registry, including its historical goals.
   `check-spec-system` checks the derived view against that registry and
   rejects mutable work state. `check-active-goal` intentionally has no
   cargo-allow equivalent because its singleton premise is being removed. The
   audit reads document structure only. Product proof still needs the recorded
   commands and their outcomes.

Legacy goals are excluded from the current graph and imported only as
historical evidence under `.adze/goals/`. The pinned current-v2 parser rejects
`roots.goals` and `active_goal_required`, so there is no live goal root or
active manifest in `.allow/`. One legacy file, `.adze/goals/active.toml`, is
still read by `check-active-goal` in the push-to-main `Source of Truth` job; it
is migration evidence, not work-selection authority.

## Selected 0.10 requirements

Choose the behavior first, then use the issue to coordinate the work.
Each link names a generation 1 obligation in an accepted spec. The issue
column can change as work moves. Closing an issue leaves the obligation
in force. The [support ledger](../status/SUPPORT_TIERS.md) owns the public
claims and their required proof.

| Requirement | Related work |
| --- | --- |
| [ADZE-SPEC-0001#production-dependency-closure](../specs/ADZE-SPEC-0001-package-surface-boundary.md#normative-requirements) | #880, #1065 |
| [ADZE-SPEC-0003#canonical-parse-product](../specs/ADZE-SPEC-0003-canonical-parse-document.md#normative-requirements) | #870, #875, #901 |
| [ADZE-SPEC-0003#parse-document-diagnostics](../specs/ADZE-SPEC-0003-canonical-parse-document.md#normative-requirements) | #875, #898 |
| [ADZE-SPEC-0003#document-local-ids](../specs/ADZE-SPEC-0003-canonical-parse-document.md#normative-requirements) | #861, #870 |
| [ADZE-SPEC-0003#selected-tree-storage](../specs/ADZE-SPEC-0003-canonical-parse-document.md#normative-requirements) | #898, #901, #870 |
| [ADZE-SPEC-0004#typed-field-projection](../specs/ADZE-SPEC-0004-typed-cst-and-ast-projections.md#normative-requirements) | #1061, #1165, #1467 |
| [ADZE-SPEC-0004#fallible-typed-extraction](../specs/ADZE-SPEC-0004-typed-cst-and-ast-projections.md#normative-requirements) | #864, #1030, #1480 |
| [ADZE-SPEC-0005#invalid-input-diagnostics](../specs/ADZE-SPEC-0005-diagnostics-and-recovery.md#normative-requirements) | #867, #875, #1071 |
| [ADZE-SPEC-0005#structured-recovery](../specs/ADZE-SPEC-0005-diagnostics-and-recovery.md#normative-requirements) | #875, #879 |
| [ADZE-SPEC-0006#selected-tree-adapter](../specs/ADZE-SPEC-0006-tree-sitter-compatibility-adapter.md#normative-requirements) | #870, #878 |
| [ADZE-SPEC-0007#canonical-ambiguity-summary](../specs/ADZE-SPEC-0007-glr-ambiguity-summary.md#normative-requirements) | #877, #1017 |
| [ADZE-SPEC-0008#versioned-projections](../specs/ADZE-SPEC-0008-json-cli-wasm-projections.md#normative-requirements) | #870, #1128 |
| [ADZE-SPEC-0009#current-attempt-edit-status](../specs/ADZE-SPEC-0009-incremental-document-lifecycle.md#normative-requirements) | #879 |
| [ADZE-SPEC-0010#declared-start-identity](../specs/ADZE-SPEC-0010-language-metadata-and-node-types.md#normative-requirements) | #862, #1426 |
| [ADZE-SPEC-0010#lexical-wrapper-identity](../specs/ADZE-SPEC-0010-language-metadata-and-node-types.md#normative-requirements) | #862, #876 |
| [ADZE-SPEC-0010#shared-language-schema](../specs/ADZE-SPEC-0010-language-metadata-and-node-types.md#normative-requirements) | #861, #870, #1467 |
| [ADZE-SPEC-0012#generated-lexer-selection](../specs/ADZE-SPEC-0012-glr-toolkit-product-contract.md#normative-requirements) | #876, #1429 |
| [ADZE-SPEC-0012#shared-operator-precedence](../specs/ADZE-SPEC-0012-glr-toolkit-product-contract.md#normative-requirements) | #876, #1060 |
| [ADZE-SPEC-0012#optional-parse-clock](../specs/ADZE-SPEC-0012-glr-toolkit-product-contract.md#normative-requirements) | #879, #867 |
| [ADZE-SPEC-0012#single-engine-dispatch](../specs/ADZE-SPEC-0012-glr-toolkit-product-contract.md#normative-requirements) | #895, #896, #897 |
| [ADZE-SPEC-0012#streaming-glr](../specs/ADZE-SPEC-0012-glr-toolkit-product-contract.md#normative-requirements) | #898, #1030 |
| [ADZE-SPEC-0012#installed-first-use](../specs/ADZE-SPEC-0012-glr-toolkit-product-contract.md#normative-requirements) | #874, #880, #1128 |
| [ADZE-SPEC-0013#checked-query-matching](../specs/ADZE-SPEC-0013-query-compatibility.md#normative-requirements) | #861, #870, #878 |
| [ADZE-SPEC-0017#arena-node-lifetime](../specs/ADZE-SPEC-0017-unsafe-invariant-contract.md#normative-requirements) | #879 |
| [ADZE-SPEC-0017#bridge-tree-ownership](../specs/ADZE-SPEC-0017-unsafe-invariant-contract.md#normative-requirements) | #871, #1072 |
| [ADZE-SPEC-0017#fallback-tree-borrows](../specs/ADZE-SPEC-0017-unsafe-invariant-contract.md#normative-requirements) | #1072, #871 |

A user should be able to try the packaged parser before publication. Exercise
the installed CLI and the generated project against the candidate registry
outside the checkout. Record package identities, results and diagnostics
separately. A private install cannot establish public availability or
authorize a release.

For #917, run `python3 scripts/test_spec_system_ledger.py` after editing the
specs. The fixture checks the registered owners, identities, generation,
status, field set and links. The pinned doc-artifact command on its own
does not validate embedded requirements or their implementation.
See [the authoring rules](../specs/README.md#normative-requirement-blocks)
for how to revise an obligation.

## Legacy migration boundary

`.adze/goals/active.toml`, its archives, older active-goal references and the
`check-active-goal` xtask command are legacy migration artifacts. Their
paused/complete/missing state is not current work-selection authority and does
not stop independent eligible work. Older plans/specs that point at that file
must be read with this migration rule.

A missing or malformed `active.toml` still fails `check-active-goal`, and that
job still runs on push to `main` and manual dispatch. Until #920 retires the
file, the checker, its workflow step and its receipt, treat the file as a real
qualification dependency even though it does not select work.

#920 owns retirement after structural parity. Do not delete or bypass an enforced
check, fabricate an active-goal row, or introduce a replacement singleton to get
a PR through. Record the exact affected check and migration owner. An unresolved
qualification blocker remains real for that lane; other useful lanes continue.
The 0.10.0 parity audit and the per-point retirement blockers are recorded in
[GOVERNANCE_PARITY_0.10.0.md](GOVERNANCE_PARITY_0.10.0.md).

## Evidence and claims

Record actual source/build identity, toolchain/features/configuration, full
commands, exit status and selected/executed/ignored test counts. A test-name
substring, helper function, cfg-disabled test, zero-test invocation or missing
failure text is not evidence that the intended behavior ran. Distinguish local
proof from actual integration qualification and landed acceptance.

A prior clean review does not suppress further substantive review. Preserve a
new finding with its owning PR or a linked follow-up. Replace weak assertions
with independent expected facts, not merely agreement between two projections
that may share the same bug. Do not bless snapshots from output alone.

Run named generators/checkers rather than hand-editing their output. Record
unavailable proof, substitutes at their actual scope, and what remains blocked.
For example, a source review or Python model check is not a Rust execution receipt.
No support-tier promotion follows from issue counts, declarations or local green.

Policy exceptions retain owner, reason, coverage, review date and required expiry.
A proposal generator does not approve an exception; an expired receipt does not
become current authorization merely because its text still matches.

## Checkpoints and blockers

After a merge or completed slice, reconcile its actual acceptance against the
landed source and select the next eligible issue. A child can finish while its
parent remains open. A finished batch, empty PR list or session progress estimate
is not the selected product endpoint.

A lane pauses when its decision/interface/capability/evidence is unavailable or
the proposed action exceeds authority. State that blocker precisely and complete
independent work. Stop the campaign only when selected acceptance is satisfied,
Steven directs a pause, or concrete blockers cover all useful remaining work.
Do not overwrite unrelated staged work or take another writer's worktree.

## Required headers and closeout

New proposals/specs/ADRs/plans retain their local templates and stable IDs.
Use `n/a` for fields that genuinely do not apply. Link the owning issues/PRs,
accepted requirements/decisions, proof, support-tier impact and policy impact.
A bundled operational-documentation change may implement one issue across
multiple entrypoints; it is not a license to mix unrelated semantic changes.

An accepted spec may carry exactly one bounded requirement block. Its fence info
string is `toml cargo-allow-requirements`; the body uses `schema_version = "1.0"`
and one `[[requirement]]` table per requirement with a document-local `id` (no
`#`), `generation`, normative `status`, `statement` and `claim_class`. The
qualified identity is `<spec-id>#<local-id>`. Normative statuses are `draft`,
`accepted`, `deferred`, `superseded`, `rejected` and `removed_with_replacement`;
never encode implementation, evidence, support, release, branch or PR state in a
requirement. A requirement never implies implementation completion, current
evidence or support promotion. See ADZE-SPEC-0003 for the first block and
[docs/specs/README.md](../specs/README.md) for the authoring shape.

Use an existing lane closeout where one is maintained, otherwise the owning
issue/PR. Record what landed, its evidence, remaining acceptance and next action.
Do not duplicate the live queue or turn historical closeouts into current status.

A cold reader should be able to locate the behavior contract, current owner,
next eligible slice, proving command, evidence limits and public claim boundary
without reconstructing the campaign from chat.
