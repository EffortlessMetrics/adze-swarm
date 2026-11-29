# Implementation slices (#918)

PR-local slices replace the repository-global active-goal model. Each slice
is a durable claim/scope contract; GitHub issues/PRs remain live coordination
state. Slices live in `.allow/spec-system/slices/adze-<issue>-<slug>-v1.toml`
(copy `_template.toml`). This checker is the local substitute until the pinned
cargo-allow 0.2.0 tool from #916 is available; it stacks on PR #1312, it does
not replace `cargo-allow check/explain/worklist`.

## Authoring

1. Pick work by issue, requirement, and seam — never by a global active goal.
2. Fill `design_reference`/`requirement_delta` with an `ADZE-SPEC-NNNN#id`
   that resolves under `docs/specs/`. Accepted requirements may stay
   `outstanding` while a planning slice lands.
3. List `owned_seams` (exclusive), `shared_seams` (coordination, not a lock),
   and `forbidden_seams`. Two concurrent slices may reference the same
   requirement (the two #918 pilots both reference
   `ADZE-SPEC-0010#generated-language-identity`) with disjoint owned seams.
4. Never store branch/head/base/worktree/worker/session/queue/progress/CI
   state; the validator rejects such keys, including suffixed variants.
5. Advance claims separately: `evidence.state = "current"` requires
   `evidence.receipt_ref`; `support_claim.state = "promoted"` requires
   implementation `implemented` plus current evidence.

## Validate

```bash
cargo xtask check-spec-slices --mode blocking
cargo xtask check-spec-slices --mode advisory
```

A conflicting `owned_seams` entry fails with both slice ids and the seam;
move it to `shared_seams` or split ownership. Closeout: when a slice lands,
set its claims to what its receipt proves, then retire it by deletion in the
retiring PR — history keeps the contract. Trivial docs fixes use
`change_class = "documentation"` and a bounded slice only when they touch a
normative seam; otherwise PR prose suffices (see `SPEC_SYSTEM.md`).

## Non-claims

No global scheduler, branch locking, serialization of unrelated work, or
support promotion from slice status alone.
