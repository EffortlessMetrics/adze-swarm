# Implementation Plans

Implementation plans are the PR-sequencing layer of the Adze source-of-truth
stack.

They answer "what lands next?" for a lane. They do not own product motivation,
behavior contracts, durable architecture decisions, generated status, or public
support claims.

## Source of truth

Plans own:

- PR-sized work items;
- dependencies and blockers;
- acceptance criteria for each work item;
- proof commands;
- rollback notes;
- handoff and closeout pointers.

Other artifacts own:

- why the work exists: `../docs/proposals/`;
- behavior contracts: `../docs/specs/`;
- durable decisions: `../docs/adr/`;
- live coordination and current work selection: GitHub issues and PRs;
- PR-local scope and seam ownership: `../.allow/spec-system/slices/`;
- public claim proof: `../docs/status/SUPPORT_TIERS.md`;
- exception receipts: `../policy/*.toml`.

## Layout

Use a stable lane directory:

```text
plans/<lane>/
  README.md
  implementation-plan.md
  closeout.md
```

## Reading earlier plans

Start with [#853](https://github.com/EffortlessMetrics/adze-swarm/issues/853)
for 0.10.0 and the [candidate receipt plan](../docs/release/candidate-receipt-plan-0.10.0.md)
for its verification steps. In older plans and closeouts, references to
`active.toml`, the former goal checker and standby decisions describe the
[retired process](../docs/reference/SPEC_SYSTEM.md#retired-active-goal-model).
Use the [operating model](../docs/reference/adze-swarm-operating-model.md)
to coordinate changes with current owners.

Earlier plans include the following campaigns.

- [`0.9.0/`](./0.9.0/README.md) for contract convergence and API foundation work.
- [`glr-toolkit/`](./glr-toolkit/productization-plan.md) for the GLR toolkit productization campaign.
- [`toolkit-excellence/`](./toolkit-excellence/implementation-plan.md) for the completed toolkit excellence and adoption campaign.
- [`release-promotion/`](./release-promotion/implementation-plan.md) for the completed readiness campaign and its [execution plan](./release-promotion/promotion-execution-plan.md). Public promotion still requires a [maintainer decision](https://github.com/EffortlessMetrics/adze-swarm/issues/325).
- [`product-gap-burn-down/`](./product-gap-burn-down/implementation-plan.md) for the completed product-objective blocker burn-down lane.
- [`user-experience-hardening/`](./user-experience-hardening/closeout.md) for the completed non-release adoption polish lane.
- [`external-scanner-recovery/`](./external-scanner-recovery/closeout.md) for the completed non-release parser-generated external-token recovery proof lane.
- [`product-proof-result-readiness/`](./product-proof-result-readiness/closeout.md) for the completed Product Proof result-readiness lane.
- [`product-proof-required-gate/`](./product-proof-required-gate/implementation-plan.md) for the completed Product Proof required-gate burn-in and promotion lane.
- [`ci-lane-policy-hygiene/`](./ci-lane-policy-hygiene/implementation-plan.md) for the completed routed CI lane map cleanup.
- [`parser-runtime-maintainability/`](./parser-runtime-maintainability/implementation-plan.md) for the completed non-release parser/runtime maintainability lane.
- [`cli-parse-surface/`](./cli-parse-surface/closeout.md) for the completed non-release CLI parse-surface hardening lane.
- [`cli-static-sexp/`](./cli-static-sexp/closeout.md) for the completed non-release CLI static S-expression output lane.
- [`cli-static-json-dot/`](./cli-static-json-dot/closeout.md) for the completed non-release CLI static JSON and DOT output lane.
- [`cli-dynamic-parse/`](./cli-dynamic-parse/closeout.md) for the completed non-release CLI dynamic parse boundary-hardening lane.
- [`incremental-document-lifecycle/`](./incremental-document-lifecycle/closeout.md) for the completed non-release incremental document lifecycle hardening lane.
- [`release-candidate-bundle/`](./release-candidate-bundle/closeout.md) for the completed non-publish release-candidate bundle lane.

## Plan header

Each implementation plan should start with linkage fields like:

```md
# Lane implementation plan

Status: active | complete | paused | superseded
Owner:
Created:
Linked proposal:
Linked specs:
Linked ADRs:
Owning issue:
Support-tier impact:
Policy impact:
```

Use `n/a` when a field does not apply.

## Work item shape

Each work item should include:

````md
## Work Item: short-id

Status: ready | active | blocked | complete | superseded
Linked proposal:
Linked spec:
Linked ADR:
Blocks:
Blocked by:

### Goal

### Production Delta

### Non-Goals

### Acceptance

### Proof Commands

```bash
git diff --check
```

### Rollback
````

## Rules

- Keep plans as queues, not product strategy documents.
- Link to specs for behavior and acceptance contracts.
- Link to ADRs for durable constraints.
- Do not copy policy ledgers or support-tier tables into plans.
- Mark completed work items with the PR or receipt that proved them.
- If proof cannot run, record the command, reason, substitute evidence, and
  whether the missing proof blocks merge.
