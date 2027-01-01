# History-Preserving Promotion Procedure (Design Only)

Status: design only — no promotion is authorized or performed by this document
Owner: release (#325)
Linked: #853 (0.10.0 endpoint), #881 (read-only promotion packet), #325 (release authority), #1125 (full #853 completion, not a bounded preview)
Support-tier impact: none
Policy impact: none now; the join commit and the ordinary merge need a public-repo policy change at candidate time (step 3)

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
current public policy; it requires the explicit policy change in step 3. The
[recommended method](#choose-a-method-under-325) accepts one public commit and
needs no policy change.

The public tip and swarm candidate have diverged. Record the actual
merge base and recompute both sides of the divergence at candidate time.
Older #325 receipts describe the pairs they measured.

## Check the proposed tree locally under Option B

Compare the two commits **before** requesting promotion or changing any
settings. An ordinary merge can retain files from public history that were
subsequently split or removed in the swarm. Even a conflict-free merge can
produce a different tree from the one the packet describes.

Use a local clone with complete history for both commits and Git with
`merge-tree --write-tree` support. Set `P` to the full public target SHA
and `H` to the full tested swarm SHA. Run from the repository root in Bash.
The probe writes temporary evidence and local Git objects. It changes no
branch, index, checkout, remote or setting.

```bash
(
  set -euo pipefail
  export LC_ALL=C GIT_NO_REPLACE_OBJECTS=1
  test "$(git rev-parse --is-shallow-repository)" = false
  for id in "$P" "$H"; do
    [[ "$id" =~ ^[0-9a-f]{40}$ ]]
    test "$(git rev-parse --verify "$id^{commit}")" = "$id"
  done
  audit=$(mktemp -d)
  printf 'Audit directory %s\n' "$audit"
  git show -s --format='%H %T' "$P" "$H" > "$audit/commits"
  git merge-base --all "$P" "$H" > "$audit/bases"
  git rev-list --left-right --count "$P...$H" > "$audit/counts"
  # Stop if public history already includes the tested commit.
  read -r public_only swarm_only < "$audit/counts"
  printf 'Public-only commits %s, swarm-only commits %s\n' "$public_only" "$swarm_only"
  test "$swarm_only" -gt 0
  git diff --no-ext-diff --no-textconv --ignore-submodules=none -M \
    --name-status "$P" "$H" > "$audit/changes"

  status=0
  git merge-tree --write-tree --name-only --no-messages "$P" "$H" \
    > "$audit/merge" || status=$?
  case "$status" in
    0|1) ;;
    *) exit "$status" ;;
  esac
  IFS= read -r projected < "$audit/merge"
  expected=$(git rev-parse --verify "$H^{tree}")
  tail -n +2 "$audit/merge" | sort -u > "$audit/conflicts"
  git diff --no-ext-diff --no-textconv --ignore-submodules=none --no-renames \
    --name-only "$expected" "$projected" | sort -u > "$audit/delta"
  comm -23 "$audit/delta" "$audit/conflicts" > "$audit/other-differences"
  wc -l "$audit/conflicts" "$audit/other-differences"
  test "$status" = 0
  test "$projected" = "$expected"
)
```

Record the exit status and retain the output with the [candidate
receipts](candidate-receipt-plan-0.10.0.md). Any failure stops the proposed
handoff. A conflicted result is diagnostic only. Review both lists, including
paths Git merged without reporting a conflict. For example, restoring
`runtime/src/document/diagnostics.rs` alongside `diagnostics/mod.rs` would
give one Rust module two definitions. Check any apparent rename against
the actual blobs.

Reconcile necessary content in the swarm through review. If either pin
changes, repeat the comparison and refresh the packet. A new candidate
needs its own proof. A matching projection establishes tree equality for
this local calculation only. Keep the independent public checks and the
actual parent and tree verification below.

## Choose a method under #325

For 0.10.0 the maintainer chose the
[join commit](#alternative-a-join-commit-that-keeps-both-histories) on
December 31, 2026, against the recommendation below. A later release needs its
own choice.

### Why the ordinary merge conflicts

The last promotion, public #795, already held the exact files of swarm commit
`464a32a9`, and public `6263c6a8` holds the exact files of swarm `aca0e161`.
The public repository only allows squash merges, so Git recorded neither fact.
It still sees `de419600` from May 15 as the newest shared commit and replays
everything both sides did since then. That gives the 272 conflicts.

The conflicts are not lost public work. When Git is told the real shared
state, the same merge has no conflicts and gives exactly the candidate's files:

```bash
git merge-tree --write-tree --merge-base=aca0e161 "$P" "$H"
```

The [review of all ten public-only commits](https://github.com/EffortlessMetrics/adze-swarm/issues/881#issuecomment-8144877852)
found no missing fix either.

### The options

Rehearsed on December 30, 2026 in a local clone with public `6263c6a8`. The
candidate was `eef82508`, and `efe7b4fb` stood in for the release after it.

| Method | Public files equal the tested files | Public settings | Next release |
| --- | --- | --- | --- |
| Ordinary merge | No, 272 conflicts | Merge commits on | Blocked |
| Resolve the conflicts by hand | No, the result is untested | Merge commits on | Depends on how it lands |
| Copy only selected files | No, the result is untested | No change | Same work again |
| Force-push swarm history | Yes, but it rewrites public history | Protection off | Clean |
| **One commit with the tested files** (recommended) | Yes | No change | Repeat this method. An ordinary merge had 53 conflicts |
| Join commit | Yes | Merge commits on, and linear history off if it is enforced | An ordinary merge was clean |

**Recommendation: one commit with the tested files.** It works with today's
squash-only setting, as the last promotion did, and one ordinary revert
undoes it. Public history gets one commit for the release. The full history
stays in `adze-swarm`, which is public, and the commit message names the exact
swarm commit. This choice can be extended later: the next promotion can use a
join commit instead. The reverse is not possible, because public history is
never rewritten.

Choose the join commit if every swarm commit must be in public history, for
example so that `git bisect` works there.

### Before either method

Account for every commit in `git rev-list "$H..$P"`. For each one, record
whether the swarm contains it, replaced it on purpose or lacks it. If a needed
change is missing, bring it into the swarm and select a new candidate.

### Recommended: one commit with the tested files

1. Create one commit `S` with the candidate's files on top of the public tip.
   Do this **once**. It runs locally and moves no branch. Git stores the time
   in the commit, so a second run gives a different `S`.

```bash
# Create S once.
(
  set -euo pipefail
  export GIT_NO_REPLACE_OBJECTS=1
  git commit-tree "$H^{tree}" -p "$P" \
    -m "release: promote 0.10.0 from adze-swarm" -m "Swarm-commit: $H"
)
```

2. Record the full SHAs of `P`, `H` and `S` in the review record. The #325
   decision must name all three. Keep `S` on a branch, so that it isn't lost.
3. Set `P`, `H` and `S` from that record and check them. This creates nothing
   and can be repeated. It replaces the local tree check in step 1.

```bash
# Check the recorded S.
(
  set -euo pipefail
  export GIT_NO_REPLACE_OBJECTS=1
  for sha in "$P" "$H" "$S"; do [[ "$sha" =~ ^[0-9a-f]{40}$ ]]; done
  test "$(git rev-list --parents -n 1 "$S")" = "$S $P"
  test "$(git rev-parse --verify "$S^{tree}")" = "$(git rev-parse --verify "$H^{tree}")"
  test "$(git show -s --format='%(trailers:key=Swarm-commit,valueonly,separator=%x2C)' "$S")" = "$H"
)
```

4. Skip steps 3 and 6 of the procedure, because no setting changes. In step 4,
   use `S` as the head of the pull request and squash it. Keep the
   `Swarm-commit` line in the squash message.
5. In step 5, run this check in place of the one there. Set `M` to the public
   commit that landed.

```bash
# Check the landed M.
(
  set -euo pipefail
  export GIT_NO_REPLACE_OBJECTS=1
  for sha in "$P" "$H" "$M"; do [[ "$sha" =~ ^[0-9a-f]{40}$ ]]; done
  test "$(git rev-list --parents -n 1 "$M")" = "$M $P"
  test "$(git rev-parse --verify "$M^{tree}")" = "$(git rev-parse --verify "$H^{tree}")"
  test "$(git show -s --format='%(trailers:key=Swarm-commit,valueonly,separator=%x2C)' "$M")" = "$H"
)
```

If `P` or `H` changes, discard `S` and repeat from item 1.

### Alternative: a join commit that keeps both histories

This method keeps the tested files and both histories. A merge commit is not
allowed on a branch that requires linear history. The settings files in both
trees declare `required_linear_history: true`, and public `main` enforced it
until December 31, 2026. The maintainer then chose this method for 0.10.0 and
decided to leave the rule off in public, because releases arrive there with full
history. Don't turn it on again after a promotion. In step 3, read the rules of
public `main`, and stop if it is on.

1. Create one commit `J` with the candidate's files and both parents. Do this
   **once**. It runs locally and moves no branch. Git stores the time in the
   commit, so a second run gives a different `J`.

```bash
# Create J once.
(
  set -euo pipefail
  export GIT_NO_REPLACE_OBJECTS=1
  git commit-tree "$H^{tree}" -p "$P" -p "$H" \
    -m "Join public history with the tested swarm candidate"
)
```

2. Record the full SHAs of `P`, `H` and `J` in the review record. The #325
   decision must name all three. Keep `J` on a branch, so that it isn't lost.
3. Set `P`, `H` and `J` from that record and check them. This creates nothing
   and can be repeated. It replaces the local tree check in step 1, which
   still fails for `P` and `H`.

```bash
# Check the recorded J.
(
  set -euo pipefail
  export GIT_NO_REPLACE_OBJECTS=1
  for sha in "$P" "$H" "$J"; do [[ "$sha" =~ ^[0-9a-f]{40}$ ]]; done
  test "$(git rev-list --parents -n 1 "$J")" = "$J $P $H"
  tree=$(git rev-parse --verify "$H^{tree}")
  test "$(git rev-parse --verify "$J^{tree}")" = "$tree"
  # Merging J into the public tip must give the tested files.
  merged=$(git merge-tree --write-tree "$P" "$J")
  test "$merged" = "$tree"
)
```

4. In step 4, use `J` as the head of the pull request, not `H`.
5. In step 5, run this check in place of the one there, which expects `H` as a
   parent of `M`. Set `M` to the public merge commit.

```bash
# Check the landed M.
(
  set -euo pipefail
  export GIT_NO_REPLACE_OBJECTS=1
  for sha in "$P" "$H" "$J" "$M"; do [[ "$sha" =~ ^[0-9a-f]{40}$ ]]; done
  test "$(git rev-list --parents -n 1 "$M")" = "$M $P $J"
  test "$(git rev-list --parents -n 1 "$J")" = "$J $P $H"
  tree=$(git rev-parse --verify "$H^{tree}")
  test "$(git rev-parse --verify "$J^{tree}")" = "$tree"
  test "$(git rev-parse --verify "$M^{tree}")" = "$tree"
)
```

If `P` or `H` changes, discard `J` and repeat from item 1.

After a revert of this method, never promote again with an ordinary merge. Git
then treats the candidate as already merged. In the rehearsal the merge
reported no conflicts and left out the candidate's files. Create a new `S` or
`J` on the reverted tip instead.

## Procedure (executed only after a future #325 Option C decision)

The steps describe an ordinary merge. The chosen method above names the steps
it replaces. The [release handoff](release-handoff-0.10.0.md) lists what must be
filled in first, and what follows a landed promotion.

### 1. Freeze and name the candidate in `adze-swarm`

- Select one clean swarm commit `H` and record its tree, toolchain and
  feature profiles. Follow [packet regeneration in section 6](candidate-receipt-plan-0.10.0.md)
  with the exact public tip `P`. Pass the same ordered `--receipt` inputs to
  generation and `--check`. An empty packet can reproduce byte for byte
  while providing no evidence for the proposed release.
- Repeat the local tree check above against the current public tip. Stop
  if either commit differs from the reviewed pair or the check fails.
- Record both required results (`Rust Small Result`, `Product Proof Result`)
  with the actual integration and landed identities. Keep cheaper PR admission
  and local tests separate from those results.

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
- Check the live base and head immediately before merging. If either moved,
  stop and return to the audit. Use a merge commit to preserve ancestry.

### 5. Two-parent verification (required before calling it landed)

Read back the public merge result. Set `M` to its full commit SHA, with
`P` and `H` still pinned to the reviewed pair. Check the actual object.

```bash
(
  set -euo pipefail
  export GIT_NO_REPLACE_OBJECTS=1
  [[ "$M" =~ ^[0-9a-f]{40}$ ]]
  test "$(git rev-list --parents -n 1 "$M")" = "$M $P $H"
  actual=$(git rev-parse --verify "$M^{tree}")
  expected=$(git rev-parse --verify "$H^{tree}")
  test "$actual" = "$expected"
)
```

- Parent 1 is the pre-promotion public tip from step 1.
- Parent 2 is exactly the swarm candidate commit `H`.
- `M^{tree}` equals `H^{tree}` (the promotion changes ancestry, not content).
  Any content difference means the merge introduced unreviewed changes.
- Required public checks pass on `M`, and the packet identity (candidate,
  public target, trees) matches the landed commit.

### 6. Restore the squash-only policy

- Immediately after verification, or on any stop after step 3, restore
  `allow_merge_commit=false`, `allow_rebase_merge=false`,
  `allow_squash_merge=true`, and record the restored settings readback.
- Leave "Require linear history" off if releases use the
  [join commit](#alternative-a-join-commit-that-keeps-both-histories).
- Read the rules of public `main` back. "Rust Small Result" must still be a
  required check. Removing a whole branch rule to change one setting also
  removes its required checks.
- The merge-commit window is a candidate-time exception, not a standing
  policy change.

### 7. Rollback (if verification or checks fail)

- If the merge outcome is uncertain, check the public PR and `main` before
  any retry. Record the observed state under #325 and stop if unresolved.
- If no merge occurred, abandon the proposed promotion. Restore any changed
  settings under step 6.
- Once `M` lands, public `main` has changed even if step 5 fails. Restore the
  policy, then have the authorized operator take any necessary revert of
  `M` through the normal protected PR path, preserving the public first
  parent. Record the result under #325. Never rewrite public history.

## Explicit non-claims

- This procedure authorizes nothing; #325 Option B (audit-only) still holds.
- No candidate is selected, promoted, tagged, signed, or published here.
- No crates.io install claim follows from a landed promotion; publication
  needs a separate #325 Option D decision with named signing, token, and
  yank/rollback owners.
- Divergence counts, check results, and settings must be re-read at
  candidate time; the values above are a dated readback, not a standing fact.
