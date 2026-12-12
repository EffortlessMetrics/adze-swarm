# ADZE-ADR-0009 — Runtime2 is a development crate

Status: accepted
Date: 2026-12-12
Owner: runtime2/tree-sitter-compat
Linked proposal: n/a
Linked specs: [ADZE-SPEC-0001](../specs/ADZE-SPEC-0001-package-surface-boundary.md)
Linked plan: n/a
Supersedes: [ADR-0007](ADR-0007-RUNTIME2-GLR-INTEGRATION.md)

## Decision on record

This records the existing package decision from
[#811](https://github.com/EffortlessMetrics/adze-swarm/pull/811) and the
supersession recorded in [#813](https://github.com/EffortlessMetrics/adze-swarm/pull/813).
The [package ledger](../../policy/package-boundary.toml) classifies
`runtime2/` as development-only. Its GLR experiments can inform the published
runtime without becoming part of the release graph.

## Consequences

Use the [support tiers](../status/SUPPORT_TIERS.md) for the public runtime
claim. Passing the runtime2 advisory smoke test applies only to that experiment.
The integration options in ADR-0007 remain historical. A future proposal to
ship runtime2 would need a package decision, a support boundary and separate
consumer evidence. This record changes none of those policies.
