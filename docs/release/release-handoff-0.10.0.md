# 0.10.0 Release Handoff

> **This page authorizes nothing.** Promotion, tags, signing, tokens and
> publishing need a decision under
> [#325](https://github.com/EffortlessMetrics/adze-swarm/issues/325). The
> recorded decision is Option B, a read-only audit.

Status: waiting for the fourth candidate
Owner: release ([#881](https://github.com/EffortlessMetrics/adze-swarm/issues/881))

This page holds what a maintainer needs to decide and carry out the release.
The generated [promotion packet](promotion-packet-0.10.0.md) holds the exact
identities, digests and receipts. The [receipt plan](candidate-receipt-plan-0.10.0.md)
holds the commands that produce them.

Every `TO FILL` is missing evidence or a missing decision. The handoff is
incomplete while one remains. Fill this page in `adze-swarm` after the freeze.
The copy inside the candidate keeps its blanks, so read the one on `main`.

## 1. Decisions for the maintainer

| Decision | Recommendation | Answer |
| --- | --- | --- |
| How the files reach public `adze` | [One commit with the tested files](history-preserving-promotion-procedure.md#choose-a-method-under-325) | TO FILL |
| Open the public promotion pull request (Option C) | After every gate in section 3 has a receipt or an accepted gap | TO FILL |
| Publish to crates.io (Option D) | Only after the landed public commit passes section 5 | TO FILL |
| Ship without a speed baseline (#869) | Accept, and make no speed claim, unless a fixed machine is available | TO FILL |
| Accept an agent's run of the eight user tasks (#1140), or have a person do them | The maintainer's choice | TO FILL |

| Role | Name |
| --- | --- |
| Promotion operator | TO FILL |
| crates.io token owner | TO FILL |
| Tag owner, and signing if wanted | TO FILL |
| Yank and rollback owner | TO FILL |
| Person who runs the check after publishing | TO FILL |

## 2. Identity

| Field | Value |
| --- | --- |
| Version | 0.10.0 |
| Candidate commit `C`, used as `H` in the promotion procedure | TO FILL |
| Candidate tree | TO FILL |
| `Cargo.lock` SHA-256 | TO FILL |
| Release graph blob | TO FILL |
| Public target `P` | `6263c6a80046d13fb98e3ad319dfe726f32f1010`, read December 30, 2026. Read it again |
| Public target tree | `565e5ea130a18cb3afcd2bbc03156de228cb8cba` |
| Promotion commit `S`, or `J` for a join | TO FILL |
| Landed public commit `M` | TO FILL after the promotion |

With `C` and `P` set, this prints the candidate's values:

```bash
(
  set -euo pipefail
  git show -s --format='commit %H%ntree   %T' "$C"
  printf 'graph  %s\n' "$(git rev-parse --verify "$C:policy/release-graph.toml")"
  printf 'lock   %s\n' "$(git show "$C:Cargo.lock" | sha256sum | cut -d' ' -f1)"
  git ls-remote --exit-code https://github.com/EffortlessMetrics/adze.git refs/heads/main
)
```

## 3. Gates

Results from earlier candidates don't count. Each row needs a link to a run on
`C`, or a gap the maintainer accepted. The rows are those of the
[receipt plan](candidate-receipt-plan-0.10.0.md).

| Rows | What it shows | Result on `C` |
| --- | --- | --- |
| A1 to A4 | Landing checks, executed tests, first project, invalid input | TO FILL |
| A5, C1, C2 | All 12 packages install and work on Linux and Windows | TO FILL |
| A6, A7 | Ambiguity and the public claims | TO FILL |
| B1 to B5 | Parser, compiler, documents, queries, diagnostics | TO FILL |
| B6 | Panic policy, API profiles, users of the API | TO FILL |
| B7 | Developer journey and recipes | TO FILL |
| C2, speed part | Baseline on a fixed machine (#869) | TO FILL |
| C3 to C6 | Command line, specifications, documents, handoff | TO FILL |
| Upgrade (#1139) | The preserved 0.9.0 application on both systems | TO FILL |
| Package-wide proof (#1058), replay (#879), nightly | Hosted runs started on `C` | TO FILL |
| Eight user tasks (#1140) | Done from the public documents alone | TO FILL |

Known gaps that ship: TO FILL from [KNOWN_RED](../status/KNOWN_RED.md) and
[support tiers](../status/SUPPORT_TIERS.md), each with its effect on a user and
its issue.

The packet generator always prints "#853 not complete" and leaves the roadmap
counts uncomputed. It cannot state that the freeze is finished, so this table
and the #853 record have to.

## 4. What changes in the public repository

Measured between public `6263c6a8` and swarm `efe7b4fb` on December 30, 2026.
Repeat it for `C`.

| Part | Change |
| --- | --- |
| Files | 2,665 paths: 1,216 added, 110 deleted, 1,339 changed |
| Workspace | Adds `grammars/python-subset`. Removes `test-mini` and `testing` |
| Published crates | 12, set by `policy/release-graph.toml`, which public doesn't have yet |
| Workflows | Adds five and removes one. None of the triggers publishes anything |
| Public API | [Upgrade guide](../how-to/upgrade-a-parser.md). Imports lost since public: TO FILL. The third candidate lost 15 |

```bash
git diff --no-renames --name-status "$P" "$C" | cut -c1 | sort | uniq -c
git diff --no-renames --name-status "$P" "$C" -- .github/workflows
```

**Files that only serve swarm work also move**, as they did in the last
promotion: `.allow/`, `.adze/`, `plans/`, agent instructions and the runner
workflows. Leaving them out would create files that no run has tested. The
effects to know about:

- `.github/settings.yml` names the repository `adze-swarm` and declares its
  branch rules. Public has carried that name since the last promotion without
  being renamed, so nothing seems to apply the file there. Before promoting,
  check that no settings app is installed on public `adze`.
- Two workflows start on the promotion pull request, `em-ci-routed-rust.yml`
  and `product-proof.yml`. On a pull request they only run the cheap checks.
  The full tests start in a merge queue, so the evidence is the run on `C`.
- `windows.yml` and `generated-replay.yml` add nightly runs in public.
- Some manual workflows need runners that public doesn't have. Don't start
  them there.

## 5. Order of operations

Stop at the first step that fails. Nothing here starts without its decision.

1. **Freeze.** Record `C`, then run the receipt plan. Fill sections 2 to 4.
2. **Decide.** The maintainer answers section 1 on #325, naming `C`, `P` and `S`.
3. **Promote (Option C).** Follow the chosen method in the
   [procedure](history-preserving-promotion-procedure.md). Pushing the branch
   needs a token that may change workflow files. Check the landed `M` with the
   script there.
4. **Check the packages again at `M`.** Run `./scripts/dry-run-publish.sh` in a
   clean checkout of `M`. Its archives can't have the checksums from the
   candidate's receipts. Cargo writes the commit into every archive, and the
   archive's `Cargo.lock` lists the checksums of the sibling crates. In a
   rehearsal of all 12 crates, nothing else differed.
5. **Prepare crates.io (Option D).** On December 30, 2026 three of the 12 names
   didn't exist there: `adze-common-type-ops-core`, `adze-tool` and `adze-cli`.
   The token must be allowed to publish new crates as well as updates, and all
   nine existing crates must list its owner. Check the three names again just
   before, because anyone can take them.
6. **Publish (Option D).** From a clean checkout of `M`, with public `adze` as
   `origin`, follow the [publish checklist](../reference/PUBLISH_CHECKLIST.md).
   `./scripts/release.sh --dry-run 0.10.0` prints the plan. The real run
   uploads the crates in order, waits between them, then creates and pushes
   `v0.10.0`. The tag is annotated and not signed. A signed tag needs a change
   to the script before the freeze.
7. **Confirm.** Run the real install check and save its output on #325. Only
   then may the documents say that `cargo install adze-cli` works.

```bash
cargo run -q -p xtask -- verify-crates-io-install adze-cli --bin adze --version 0.10.0 --locked
```

8. **Announce.** Publish the 0.10.0 section of the [changelog](../../CHANGELOG.md)
   as the release notes. The newest `adze` on crates.io is 0.8.0, so the notes
   must link [Upgrading from 0.8.0](../how-to/upgrade-a-parser.md#upgrading-from-080).
   The upgrade proof starts from 0.9.0, which was never published there.
   Before the freeze, move the entries under "Unreleased" into 0.10.0.

## 6. Stop and undo

| When | Do this |
| --- | --- |
| `C` or `P` changed, or a tree differs | Stop. Make a new promotion commit and repeat the decision |
| A public check fails before the merge | Close the pull request. Public is unchanged |
| `M` is wrong after the merge | Revert it through a normal pull request. Never rewrite history. Record it on #325 |
| Publishing stops partway | Run `release.sh` again from `M`. It skips what `M` already uploaded |
| The fix needs a source change after any upload | Release a new version. An uploaded version can't be replaced |
| A published crate is harmful | The yank owner yanks all 12 at 0.10.0, last crate first, and says so on #325 and in the public repository. Yanking hides a version from new projects. It deletes nothing |

## 7. Rehearsal record

December 30, 2026, in a local clone. Nothing was pushed to public `adze`, and no
crate or tag was published.

- The recommended method and the join commit both landed with exactly the
  candidate's files, a second promotion worked, and a revert restored the old
  public files.
- All 12 crates packaged at swarm `efe7b4fb` and again at a promotion commit
  with the same files. The archives differed only as described in step 4.
- Not rehearsed: GitHub's own squash, public branch protection and an upload to
  crates.io.

Repeat the promotion commit and its checks for `C`: TO FILL
