# 0.10.0 Release Handoff

> **This page authorizes nothing.** Promotion, tags, signing, tokens and
> publishing need a decision under
> [#325](https://github.com/EffortlessMetrics/adze-swarm/issues/325). The
> recorded decision is Option B, a read-only audit.

Status: **superseded. Do not publish `9ee0c2d8`.** A fifth candidate will replace it
Owner: release ([#881](https://github.com/EffortlessMetrics/adze-swarm/issues/881))

Tests with real files after the runs found faults in the fourth candidate.
With `glr`, imported grammars can use about 5 GB of memory on a common shell
script, and can refuse valid C++ files or give a wrong tree. The fifth candidate
will be `9ee0c2d8` plus only those fixes. Everything below describes the fourth
candidate and has to be repeated on the fifth.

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
| Ship without a speed baseline (#869) | Accept, and make no speed claim, unless a fixed machine is available | Confirmed by the maintainer on December 30, 2026: 0.10.0 ships without speed claims |
| Accept an agent's run of the eight user tasks (#1140), or have a person do them | Accept, labelled agent-only | Confirmed by the maintainer on December 30, 2026: the agent's run counts, labelled agent-only |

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
| Candidate commit `C`, used as `H` in the promotion procedure | `9ee0c2d88cba2488b2c358504a1f471d91cabb0c` |
| Candidate tree | `ddcd90598c1e17d32f9f434e05abb035b160e568` |
| `Cargo.lock` SHA-256 | `a239291e4c87b35f7c005f713328d97dc20f4c5681466f0ba4bfce4e4f30d847` |
| Release graph blob | `44eece2d4ce2b083d72cce4d108b688dc365ae7a` |
| Public target `P` | `6263c6a80046d13fb98e3ad319dfe726f32f1010`, read again at the freeze on December 30, 2026. Read it once more before promoting |
| Public target tree | `565e5ea130a18cb3afcd2bbc03156de228cb8cba` |
| Promotion commit `S`, or `J` for a join | TO FILL. Create it when the method is chosen |
| Landed public commit `M` | TO FILL after the promotion |

Publish `C`, not the tip of swarm `main`. Tests and documents may land after the
freeze, and no run on `C` covers them.

If a fault needs a new candidate, start a branch at `C`, add only the fix and
freeze that commit. The first step of the receipt plan takes the tip of `main`,
so set its commit by hand. Start the hosted runs from that branch. A run on
`main` would test other files. The merge queue only covers `main`, so row A1
needs its own run or an accepted gap.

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
| A1 to A4 | Landing checks, executed tests, first project, invalid input | A1: [Rust](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52794371420) and [Product on Linux and Windows](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52794371402) passed in the merge queue on `C` itself. A2: 94 Rust and 180 Python tests passed. A3: 65 command-line tests passed. `just ci-supported` passed [on GitHub](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798883962/job/163430934861) with 71,307 tests, 17 ignored. **The local run of it failed**, see below. A4: 29 tests passed |
| A5, C1, C2 | All 12 packages install and work on Linux and Windows | All seven checks passed on [Linux](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798943050) and [Windows](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798954064), with three starter tests on each. The two receipt files are not compared byte for byte yet, because the project can't reach their download host (`*.blob.core.windows.net`): TO FILL. C1 passed locally on Linux |
| A6, A7 | Ambiguity and the public claims | Passed locally on Linux: the precedence test, 93 product tests, 59 refusal tests and the README claim test |
| B1 to B5 | Parser, compiler, documents, queries, diagnostics | Passed. B1: 11,387 tests. B2: 26,278. B3: 55. B4: 35. B5: 41 |
| B6 | Panic policy, API profiles, users of the API | **One failure**, see below. The policy checks, the six API profiles, the API record and 14 API contract tests passed |
| B7 | Developer journey and recipes | The first-hour journey and 84 cookbook tests passed |
| C2, speed part | Baseline on a fixed machine (#869) | Not measured. Accepted gap, so 0.10.0 makes no speed claim |
| C3 to C6 | Command line, specifications, documents, handoff | C3: the process checks passed in the [Product run](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798933439) on Linux and Windows, and 158 tests passed locally on Linux. C4: no blocking finding, and 211 advisory notes about overlapping work areas, so the script exits with 1. C5: book check, documentation builds and 28 example tests passed. C6: section 1 |
| Upgrade (#1139) | The preserved 0.9.0 application on both systems | [Passed on Linux and Windows](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798933439) |
| Package-wide proof (#1058), replay (#879), nightly | Hosted runs started on `C` | [Package-wide](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798921737) passed: 30 commands, 12,274 tests, 10 ignored. [Replay](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798904186) passed. [Core tests](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798893967) passed: 10,907 tests. [Windows](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798913733) passed: 69,237 tests, 43 ignored. [Full CI](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52798883962): 57 jobs passed. The advisory Minimal Versions job failed, as before, and two jobs that only run on pull requests were skipped |
| Eight user tasks (#1140) | Done from the public documents alone | Agent-only evidence. One fresh agent finished all eight on Linux without help and with no wrong value. How well people manage is not evaluated |

The local runs used Linux. Their exit codes and counts are in
[`receipts/9ee0c2d8`](receipts/9ee0c2d88cba2488b2c358504a1f471d91cabb0c/), one file for each gate. The optional
feature runs passed too, with 13,694 runtime and 255 example tests among them.

**Three local commands didn't exit cleanly on `C`:**

- **B6, `closed_output_pipe_does_not_panic`** in `samples/downstream-demo` failed
  once. The other 42 tests passed, and so did 10,000 repeats and one
  single-threaded run of the file. The likely cause is a race in the test, not a
  fault in Adze: a child that a neighbouring test starts can briefly keep the
  closed pipe open, so the write succeeds. A small program showed the same
  effect, but the cause of the original failure is not proven. The project decided
  that it doesn't stop the candidate. A fix for the test is
  ready but isn't in `C`.
- **A3, `just ci-supported`** ended with exit 101. All 71,207 tests had passed
  when the disk filled up. In a repeat of the tooling stage,
  `test_clean_filter_cannot_hide_distinct_source` failed, because Git in that
  environment doesn't run filter programs. The commands after it passed one by
  one. The run on GitHub passed, with that test.
- **C4, `scripts/spec-system.sh`** exits with 1 over the 211 advisory notes.

Known gaps that ship. The full list is under "Limits users meet" in
[KNOWN_RED](../status/KNOWN_RED.md), and [support tiers](../status/SUPPORT_TIERS.md)
says how far each feature can be relied on.

| Gap | Effect on a user | Issue |
| --- | --- | --- |
| Recovery in ambiguous grammars | With `glr`, a grammar with conflicts stops at the first mistake and keeps no tree | #875 |
| No time limit | Long ambiguous input can take seconds and gigabytes of memory | |
| Two leaves with the same pattern | Valid input can be refused when the later one is declared first | #876 |
| Imported Tree-sitter grammars | Can refuse files or give another tree | #876 |
| Reparsing | Always parses the whole source | |
| Dynamic loading | `adze parse --dynamic` is refused | #872 |
| Implementation modules | Still in the public documentation and can change | #897 |
| macOS | No test runs there | |
| Oldest allowed dependency versions | Not tested. The advisory job fails | |

The packet generator always prints "#853 not complete" and leaves the roadmap
counts uncomputed. It cannot state that the freeze is finished, so this table
and the #853 record have to.

## 4. What changes in the public repository

Measured between public `6263c6a8` and `C`.

| Part | Change |
| --- | --- |
| Files | 2,710 paths: 1,258 added, 111 deleted, 1,341 changed |
| Workspace | Adds `grammars/python-subset`. Removes `test-mini` and `testing` |
| Published crates | 12, set by `policy/release-graph.toml`, which public doesn't have yet |
| Workflows | Adds five and removes one. None of the triggers publishes anything |
| Public API | [Upgrade guide](../how-to/upgrade-a-parser.md). The third candidate lost 15 imports that public had. The API record lists no item removed since then |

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

8. **Announce.** Publish the 0.10.0 section of the changelog **at `C`** as the
   release notes: `git show "$C:CHANGELOG.md"`. The one on swarm `main` moves
   on. The newest `adze` on crates.io is 0.8.0, so the notes must link
   [Upgrading from 0.8.0](../how-to/upgrade-a-parser.md#upgrading-from-080).
   The upgrade proof starts from 0.9.0, which was never published there.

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

December 30, 2026, on `C` in a local clone. Nothing was pushed to public
`adze`, and no crate or tag was published.

- An ordinary merge still has 272 conflicts.
- The recommended method and the join commit both landed with exactly the
  candidate's files. The checks refused a wrong candidate, base, tree, trailer
  and landed commit. A revert restored the old public files.
- `./scripts/dry-run-publish.sh` packaged and built all 12 crates from their
  archives on a rehearsal promotion commit.
- The 12 archives from `C` and from that commit differed only as described in
  step 4.
- The three new crate names were still free on crates.io.
- Not rehearsed: GitHub's own squash, public branch protection and an upload to
  crates.io.
