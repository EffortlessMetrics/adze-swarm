# Specs

Specs are the behavior-contract layer. They define what must be true, what is
out of scope, how the behavior is accepted, and which proof commands establish
the contract.

Specs are not proposals, ADRs, or task plans. They should link to those layers
instead of copying their contents.

## Source Of Truth

Specs own:

- behavior requirements
- non-goals
- acceptance examples
- required evidence
- implementation ownership boundaries
- test and CI proof mapping
- support-tier promotion criteria

Other artifacts own:

- why the work exists: `docs/proposals/`
- durable architecture decisions: `docs/adr/`
- PR-sized sequencing: `plans/<milestone>/`
- live coordination and current work selection: GitHub issues and PRs
- product claim proof mapping: `docs/status/SUPPORT_TIERS.md`
- exception ledgers: `policy/*.toml`

There is no checked-in repository-global active goal. PR-local scope lives in
PR prose until schema-v2 slices land under `.allow/spec-system/slices/` (#918).

## Naming

Use stable IDs:

```text
ADZE-SPEC-0001-short-kebab-title.md
```

Examples:

```text
ADZE-SPEC-0001-package-surface-boundary.md
ADZE-SPEC-0002-ci-economics.md
ADZE-SPEC-0003-canonical-parse-document.md
ADZE-SPEC-0004-typed-cst-and-ast-projections.md
ADZE-SPEC-0005-diagnostics-and-recovery.md
ADZE-SPEC-0006-tree-sitter-compatibility-adapter.md
ADZE-SPEC-0007-glr-ambiguity-summary.md
ADZE-SPEC-0008-json-cli-wasm-projections.md
ADZE-SPEC-0009-incremental-document-lifecycle.md
ADZE-SPEC-0010-language-metadata-and-node-types.md
ADZE-SPEC-0011-product-proof-and-support-tiers.md
ADZE-SPEC-0012-glr-toolkit-product-contract.md
ADZE-SPEC-0013-query-compatibility.md
ADZE-SPEC-0014-performance-and-regression.md
ADZE-SPEC-0015-required-merge-gate-contract.md
ADZE-SPEC-0016-test-api-feature-contract.md
ADZE-SPEC-0017-unsafe-invariant-contract.md
ADZE-SPEC-0018-golden-test-reference-contract.md
ADZE-SPEC-0019-nullable-first-follow-conformance-profile.md
```

## Header

Every spec should start with:

```md
Status: proposed | accepted | implemented | superseded
Owner:
Created:
Linked proposal:
Linked ADRs:
Linked plan:
Linked issues:
Linked PRs:
Support-tier impact:
Policy impact:
```

## Template

```md
# ADZE-SPEC-0001: Title

Status:
Owner:
Created:
Linked proposal:
Linked ADRs:
Linked plan:
Linked issues:
Linked PRs:
Support-tier impact:
Policy impact:

## Problem

What behavior or contract gap exists?

## Behavior

What must be true?

## Non-Goals

What is out of scope?

## Required Evidence

What proof is required?

## Acceptance Examples

Concrete examples of accepted and rejected behavior.

## Test Mapping

Which tests, fixtures, or snapshots cover this contract?

## Implementation Mapping

Which crates, modules, docs, or policy files own the implementation?

## CI Proof

Which commands and CI lanes prove the contract?

## Metrics And Promotion Rule

What moves this from experimental/advisory to stable?
```

## Normative requirement blocks

An accepted spec may carry exactly one bounded requirement block. The opening
fence carries the info string `toml cargo-allow-requirements`; the body uses
`schema_version = "1.0"` and one `[[requirement]]` table per requirement:

```toml
schema_version = "1.0"

[[requirement]]
id = "document-local-id"
generation = 1
status = "accepted"
statement = "What must be true."
claim_class = "runtime_behavior"
```

Rules:

- `id` is local to the spec: non-empty, no `#`. The qualified identity is
  `<spec-id>#<local-id>`.
- `generation` is at least 1; bump it when the meaning changes rather than
  editing an accepted statement silently.
- `status` is normative only: `draft`, `accepted`, `deferred`, `superseded`,
  `rejected`, `removed_with_replacement`.
- `claim_class` is `runtime_behavior` in the pinned contract.
- Do not store branch, head, worktree, worker, session, reviewer, queue,
  progress, CI or release state in a requirement.
- A requirement is never implementation completion, current evidence, a
  support promotion or a release authorization.

The [0.10 requirement index](../reference/SPEC_SYSTEM.md#selected-010-requirements)
links each selected behavior to its owning spec and related work. Update the
index and run `python3 scripts/test_spec_system_ledger.py` when adding a block.
Keep generation changes explicit in the fixtures and check each affected
slice against the new meaning. See the [governance parity audit](../reference/GOVERNANCE_PARITY_0.10.0.md)
for the boundaries of each check.

## Duplication Rule

Specs may reference product claims in `docs/status/SUPPORT_TIERS.md`, but must
not copy the full feature-to-proof table. Specs may reference CI economics and
exceptions in `policy/*.toml`, but must not copy policy ledgers into prose.
