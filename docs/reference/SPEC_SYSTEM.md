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

Until #918's structural slice format lands, carry equivalent scope, requirements
and seam information in PR prose. The pinned contract already parses schema-v2
slices under `.allow/spec-system/slices/`; Adze has no slice files yet. Do not
wait for the entire governance migration
to begin an otherwise specified, independently testable product repair.

## Current-v2 bootstrap (#916)

Use [cargo-allow 0.2.0 at 0d7c1778b09bbdfeca9d5087acc69b46cbf83602](https://github.com/EffortlessMetrics/cargo-allow/tree/0d7c1778b09bbdfeca9d5087acc69b46cbf83602).
The revision is pinned in `scripts/spec-system.sh` (the `revision=` assignment);
the pinned
checkout's `[workspace.package] version` is `0.2.0` and the built binary reports
`cargo-allow 0.2.0`. That revision is an unpublished source candidate, not a
crates.io release the script could install by version.

The local entry point requires Bash, Git, Python 3.11+ and the Rust toolchain in
`rust-toolchain.toml`. Run from the repository root. There is no CI job for this
profile yet: no workflow or `just` recipe invokes `scripts/spec-system.sh`, and
#919 owns wiring it and publishing its artifacts.

```bash
python3 scripts/test_spec_system_ledger.py
scripts/spec-system.sh
scripts/spec-system.sh explain ADZE-SPEC-0011
cargo run -q --locked -p xtask -- check-doc-artifacts --mode blocking
cargo run -q --locked -p xtask -- check-active-goal --mode blocking
cargo run -q --locked -p xtask -- check-spec-system --mode blocking
```

Those three `xtask` checks are separate controls, not steps inside
`scripts/spec-system.sh`. At this readback `check-doc-artifacts` and
`check-active-goal` run only in the push-to-main/dispatch `Source of Truth` job
in `.github/workflows/ci-policy.yml`, and `check-spec-system` is local-only.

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
   parity and the #920 cutover: `check-doc-artifacts` validates the native
   registry (127 artifacts today, including 39 legacy goals);
   `check-spec-system` checks the derived view against that registry and
   rejects mutable work state; `check-active-goal` intentionally has no
   cargo-allow equivalent because its singleton premise is being removed. The
   audit reads document structure only. Product proof still needs the recorded
   commands and their outcomes.

Legacy goals are excluded from the current graph and imported only as
historical evidence under `.adze/goals/`. The pinned current-v2 parser rejects
`roots.goals` and `active_goal_required`, so there is no live goal root or
active manifest in `.allow/`. One legacy file, `.adze/goals/active.toml`, is
still read by `check-active-goal` in the push-to-main `Source of Truth` job; it
is migration evidence, not work-selection authority.

#917 owns the normative requirement blocks. One spec, ADZE-SPEC-0003, carries a
block today. Its requirement fields match the pinned parser, but the pinned
`check`/`explain` doc-artifacts graph does not expose requirement blocks, so the
block is fixture-guarded by `scripts/test_spec_system_ledger.py` until #917/#919
close that gap. #918 owns schema-v2 PR-local slices; the pinned contract already
parses them under `.allow/spec-system/slices/`, and Adze has none yet.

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
