# History-Preserving Promotion Procedure (Design Only)

Status: design only — no promotion is authorized or performed by this document
Owner: release (#325)
Linked: #853 (0.10.0 endpoint), #881 (read-only promotion packet), #325 (release authority), #1125 (full #853 completion, not a bounded preview)
Support-tier impact: none
Policy impact: none now; a public-repo policy change is required at candidate time (step 3)

## Boundary

`EffortlessMetrics/adze-swarm` is the development and proof factory.
Public `EffortlessMetrics/adze` is the release, publishing, and external
contribution intake surface.

The recorded decision under #325 is **Option B: audit-only**. No promotion,
public pull request, tag, signing, Cargo-token use, registry mutation, or
crates.io publication is authorized by this procedure, by #853, or by the
promotion packet. Ordinary engineering in `adze-swarm` is authorized; every
public-repo mutation below is a future, separately authorized step.

This document designs the procedure so a future maintainer decision does not
have to improvise it under time pressure. It performs no mutation itself.

## Verified starting facts (read-only readback)

Recorded here as evidence, to be re-verified at candidate time:

| Fact | Value |
| --- | --- |
| Public repo merge policy | `allow_squash_merge=true`, `allow_merge_commit=false`, `allow_rebase_merge=false` (squash-only) |
| Public target commit in the current packet | `6263c6a80046d13fb98e3ad319dfe726f32f1010` |
| Parents of `6263c6a8` | exactly one: `8e0f9e4c3c127c848f1a46eaf22eafcae101de7b` |
| Current packet candidate (not selected, not promoted) | see `docs/release/promotion-packet-0.10.0.md` |

Because public `main` is squash-only, a normal promotion pull request would
collapse the swarm candidate's history into a single squashed commit. That
loses ancestry, per-commit proof linkage, and bisectability across the
promotion boundary. Preserving history therefore cannot be done under the
current public policy; it requires the explicit policy change in step 3.

The swarm and public histories have diverged at `6263c6a8`: the public tip is
not an ancestor of the swarm candidate, and the swarm candidate is not a
descendant of the public tip. Any drift counts quoted in older #325 receipts
(for example an earlier `10 left / 625 right` readback) are stale at candidate
time and must be recomputed, not reused.

## Procedure (executed only after a future #325 Option C decision)

### 1. Freeze and name the candidate in `adze-swarm`

- Select one exact swarm commit `H` (tree, dirty state, toolchain, and
  feature profile recorded) and regenerate the #881 promotion packet for it:
  `cargo run -q -p xtask -- promotion-packet --source <H> --public-target <public-tip> --version 0.10.0 --output docs/release`, then the `--check` form.
- Recompute divergence read-only: `git rev-list --left-right --count <public-tip>...<H>`
  and `git merge-base <public-tip> <H>`. Record both; do not relabel an older
  receipt as this candidate's receipt.
- Record the required aggregate results (`Rust Small Result`,
  `Product Proof Result`) for the exact candidate head. Local proof is not
  landed public proof.

### 2. Record the authorization

- A maintainer records an explicit #325 Option C decision naming the exact
  swarm commit, the exact public target, and the named promotion operator.
  Option B (audit-only) does not satisfy this step. Tagging, signing,
  publishing, and token use remain unauthorized under Option C.

### 3. Temporarily change the public merge policy (candidate time only)

- The named operator changes public `EffortlessMetrics/adze` settings to
  allow merge commits (`allow_merge_commit=true`) for the promotion window
  only. This policy change is required precisely because the repo is
  squash-only today; skipping it makes history preservation impossible and
  silently degrades the promotion to a squash.
- Record the before/after settings readback in the promotion pull request.
- No branch-protection relaxation, required-check removal, or force-push is
  part of this step.

### 4. Open the promotion pull request as a true merge

- Base: the exact public tip recorded in step 1. Head: a branch whose tip is
  the exact swarm candidate commit `H` (pushed to the public repo only under
  the step 2 authorization; this design document pushes nothing).
- Merge with a merge commit, never squash or rebase, so the resulting commit
  `M` has the candidate's ancestry intact.

### 5. Two-parent verification (required before calling it landed)

All of the following must hold for the merge commit `M`; any failure stops
the procedure and is reported, not repaired by force-push:

```bash
git cat-file -p M                 # shows exactly two parent lines
git rev-list --parents -n 1 M     # exactly: M <parent1> <parent2>
git rev-parse M^{tree}            # equals the candidate tree from step 1
git diff M^{tree} <candidate-tree>  # empty
```

- Parent 1 is the pre-promotion public tip from step 1.
- Parent 2 is exactly the swarm candidate commit `H`.
- `M^{tree}` equals `H^{tree}` (the promotion changes ancestry, not content).
  Any content difference means the merge introduced unreviewed changes.
- Required public checks pass on `M`, and the packet identity (candidate,
  public target, trees) matches the landed commit.

### 6. Restore the squash-only policy

- Immediately after verification, restore
  `allow_merge_commit=false`, `allow_rebase_merge=false`,
  `allow_squash_merge=true`, and record the restored settings readback.
- The merge-commit window is a candidate-time exception, not a standing
  policy change.

### 7. Rollback (if verification or checks fail)

- Before step 6, abandon the promotion branch; public `main` is untouched.
- After a landed `M`, rollback is a revert of `M` on public `main` through
  the normal (restored, squash) pull-request path, recorded under #325.
  History is never rewritten on the public repo: no force-push, no
  `filter-branch`/`filter-repo`, no ref deletion to undo a promotion.

## Explicit non-claims

- This procedure authorizes nothing; #325 Option B (audit-only) still holds.
- No candidate is selected, promoted, tagged, signed, or published here.
- No crates.io install claim follows from a landed promotion; publication
  needs a separate #325 Option D decision with named signing, token, and
  yank/rollback owners.
- Divergence counts, check results, and settings must be re-read at
  candidate time; the values above are a dated readback, not a standing fact.
