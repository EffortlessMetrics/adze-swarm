# 0.10.0 Release Handoff

**Adze 0.10.0 is published.** All 12 crates are on crates.io and the tag
`v0.10.0` points to public commit `36f4f30a`. The
[receipt](receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/published.txt) has the
checksums and the install check. This page is now the record of that release. It
authorizes no other one.

Status: published on December 31, 2026 (UTC)
Owner: release ([#881](https://github.com/EffortlessMetrics/adze-swarm/issues/881))

The fourth candidate, `9ee0c2d8`, is superseded. Tests with real files found
faults in it. [Its record](https://github.com/EffortlessMetrics/adze-swarm/blob/70384a31/docs/release/release-handoff-0.10.0.md)
stays in the history of this page. Its results don't count for the fifth.

This page holds what a maintainer needs to decide and carry out the release.
The generated [promotion packet](promotion-packet-0.10.0.md) holds the exact
identities, digests and receipts. The [receipt plan](candidate-receipt-plan-0.10.0.md)
holds the commands that produce them.

One gap was never closed: the Linux and Windows receipt files were not compared byte
for byte (rows A5, C1 and C2). The decision page listed it as open when the
maintainer approved publishing. The copy inside the candidate keeps its blanks, so
read the one on `main`.

## 1. Decisions for the maintainer

| Decision | Recommendation | Answer |
| --- | --- | --- |
| How the files reach public `adze` | [One commit with the tested files](history-preserving-promotion-procedure.md#choose-a-method-under-325) | December 31, 2026: the maintainer chose the full history, so the [join commit](history-preserving-promotion-procedure.md#alternative-a-join-commit-that-keeps-both-histories) |
| Open and merge the public promotion pull request (Option C) | After every gate in section 3 has a receipt or an accepted gap | December 31, 2026: the maintainer approved opening and then merging [public PR 799](https://github.com/EffortlessMetrics/adze/pull/799) |
| Publish to crates.io (Option D) | Only after the landed public commit passes section 5 | December 31, 2026: approved by the maintainer, on condition that the candidate check for refused languages, the merge and the trial run passed. All three did |
| Ship without a speed baseline (#869) | Accept, and make no speed claim, unless a fixed machine is available | Confirmed by the maintainer on December 30, 2026: 0.10.0 ships without speed claims |
| Accept an agent's run of the eight user tasks (#1140), or have a person do them | Accept, labelled agent-only | Confirmed by the maintainer on December 30, 2026: the agent's run counts, labelled agent-only |

| Role | Name |
| --- | --- |
| Promotion operator | The maintainer changed the settings. Claude merged with the approval above |
| crates.io token owner | The maintainer (`EffortlessSteven`), through the public repository secret `CARGO_REGISTRY_TOKEN` |
| Tag owner, and signing if wanted | The release run created the tag. It is not signed |
| Yank and rollback owner | The maintainer, as the only owner of the crates |
| Who ran the check after publishing | Claude, on Linux |

## 2. Identity

| Field | Value |
| --- | --- |
| Version | 0.10.0 |
| Candidate commit `C`, used as `H` in the promotion procedure | `39e9b14502a347fe54599bb09c7e086a45d47b9f` on branch `claude/project-thread-emngdz` |
| Candidate tree | `e6f39d2998cfe99f68353d01cddbae2ac203d598` |
| `Cargo.lock` SHA-256 | `a239291e4c87b35f7c005f713328d97dc20f4c5681466f0ba4bfce4e4f30d847` |
| Release graph blob | `44eece2d4ce2b083d72cce4d108b688dc365ae7a` |
| Public target `P` | `6263c6a80046d13fb98e3ad319dfe726f32f1010`, read again at the freeze on December 30, 2026. Read it once more before promoting |
| Public target tree | `565e5ea130a18cb3afcd2bbc03156de228cb8cba` |
| Promotion commit `J` | `d55be7bb33441f1953f8fff84074994a2dacf2da`, on public branch `claude/promote-0.10.0` |
| Landed public commit `M` | `36f4f30a7c5413719cd46fcfdd63c8d92efccbb9`, with parents `P` and `J` and the candidate's tree |

`C` is the fourth candidate plus the five commits below. It was built on its own
branch, because `main` already held other changes. Public `main` and the tag now
hold it too, so that branch is no longer needed.

| Commit | Change since the fourth candidate |
| --- | --- |
| `03990610` | With `glr`, an imported grammar whose scanner gives empty tokens no longer uses gigabytes on some files. A 243 KB shell script took 5 GB and 8 seconds, and now takes 0.4 GB and under a second |
| `bb3ba827` | With `glr`, each reading of ambiguous input in an imported grammar takes its own token. Many C++ and Bash files were refused or got a wrong tree |
| `39e9b145` | Imported grammars skip a byte order mark at the start of the text |
| `95601837` | `adze-tool` requires `unicode-normalization` 0.1.2. A project whose lockfile held 0.1.0 or 0.1.1 could not build |
| `e328f50f` | Changes one test only: parallel demo tests no longer hold a closed pipe open |

`Cargo.lock` and the release graph are unchanged. The fixes add two public
methods, `Driver::read_tokens_per_stack` and `Driver::start_at`, in
`adze-glr-core`, and one field to a struct in an implementation module. An independent comparison with the fourth candidate over 54 random grammars
and 8,770 parses found no valid tree changed and no invalid input accepted.

If another fault needs a new candidate, follow
[section 7 of the receipt plan](candidate-receipt-plan-0.10.0.md#a-replacement-candidate-after-main-has-moved-on).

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
| A1 to A4 | Landing checks, executed tests, first project, invalid input | A1: `C` never passed the merge queue, so the [Rust](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854155256), [Product on Linux and Windows](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854129665) and [CI policy](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854163170) runs on its branch stand in. All three passed. Of the two checks that only run in a queue, the proof receipt targets passed with 32 tests, and the config edit check found nothing to test, because `C` changes none of its files. A2: 94 Rust and 180 Python tests passed. A3: 65 command-line tests passed. `just ci-supported` passed [on GitHub](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854089409/job/163618788794) with 71,308 tests, 17 ignored. **The local run of it failed**, see below. A4: 29 tests passed |
| A5, C1, C2 | All 12 packages install and work on Linux and Windows | All seven checks passed on [Linux](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854138236) and [Windows](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854146723), with three starter tests on each. The two receipt files are not compared byte for byte yet, because the project can't reach their download host (`*.blob.core.windows.net`). The release shipped with this gap. C1: the graph and package limits passed locally on Linux |
| A6, A7 | Ambiguity and the public claims | Passed locally on Linux: the precedence test, 93 product tests, 59 refusal tests and the README claim test |
| B1 to B5 | Parser, compiler, documents, queries, diagnostics | Passed. B1: 11,387 tests. B2: 26,279. B3: 55. B4: 35. B5: 41 |
| B6 | Panic policy, API profiles, users of the API | Passed: the policy checks, the six API profiles, the API record, 14 API contract tests and 43 tests of the sample project |
| B7 | Developer journey and recipes | The first-hour journey and 84 cookbook tests passed |
| C2, speed part | Baseline on a fixed machine (#869) | Not measured. Accepted gap, so 0.10.0 makes no speed claim |
| C3 to C6 | Command line, specifications, documents, handoff | C3: the process checks passed in the [Product run](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854129665) on Linux and Windows, and 158 tests passed locally on Linux. C4: no blocking finding, and 211 advisory notes about overlapping work areas, so the script exits with 1, as on the fourth candidate. C5: book check, documentation builds and 28 example tests passed. C6: section 1 |
| Upgrade (#1139) | The preserved 0.9.0 application on both systems | [Passed on Linux and Windows](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854129665) |
| Package-wide proof (#1058), replay (#879), nightly | Hosted runs started on `C` | [Package-wide](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854121414) passed: 30 commands, 12,274 tests, 10 ignored. [Replay](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854105448) passed. [Core tests](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854097497) passed: 10,908 tests. [Windows](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854113707) passed: 69,238 tests, 43 ignored. [Full CI](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/52854089409): 57 jobs passed. The advisory Minimal Versions job failed, as before, and two jobs that only run on pull requests were skipped |
| Eight user tasks (#1140) | Done from the public documents alone | Agent-only evidence, which the maintainer accepted. One fresh agent finished all eight on Linux without outside help and with no wrong value. Windows, macOS, an installed package and how well people manage are not covered |

The local runs use Linux. Their exit codes and counts are in
[`receipts/39e9b145`](receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/), one file for each gate. All 30
commands of Gate B, optional features included, passed at the first attempt.
Outside the plan, imported grammars were compared with Tree-sitter again, the
published Go grammar among them, and matched.

**Two local commands didn't exit cleanly on `C`:**

- **A3, `just ci-supported`** ended with exit 1. All 71,287 tests had passed.
  The script test `test_clean_filter_cannot_hide_distinct_source` then failed,
  because Git in that environment doesn't run filter programs. The commands
  after it passed one by one. The run on GitHub passed, with that test.
- **C4, `scripts/spec-system.sh`** exits with 1 over the 211 advisory notes.

Known gaps that ship. The full list is under "Limits users meet" in
[KNOWN_RED at `C`](https://github.com/EffortlessMetrics/adze-swarm/blob/39e9b14502a347fe54599bb09c7e086a45d47b9f/docs/status/KNOWN_RED.md), and
[support tiers at `C`](https://github.com/EffortlessMetrics/adze-swarm/blob/39e9b14502a347fe54599bb09c7e086a45d47b9f/docs/status/SUPPORT_TIERS.md)
says how far each feature can be relied on. The pages on `main` describe the next
release.

| Gap | Effect on a user | Issue |
| --- | --- | --- |
| Recovery in ambiguous grammars | With `glr`, a grammar with conflicts stops at the first mistake and keeps no tree | #875 |
| No time limit | Long ambiguous input can take seconds and gigabytes of memory | |
| Two leaves with the same pattern | Valid input can be refused when the later one is declared first | #876 |
| Imported Tree-sitter grammars | Can refuse files or give another tree | #876 |
| Reparsing | Always parses the whole source | |
| Dynamic loading | `adze parse --dynamic` is refused | #872 |
| Implementation modules | Still in the public documentation and can change | #897 |
| macOS | Only checked once, by hand: a [run on `C`](https://github.com/EffortlessMetrics/adze-swarm/actions/runs/53045399465) on arm64 installed the command, built, tested and parsed a new project, and ran the C and C++ scanners. The job is marked as failed, because its own check expected another exit code from `adze doctor` | |
| `validate_fields()` and `validate_children()` | They can report errors for valid documents: with `glr` when an optional part is used, and with imported grammars, for example on many Go and Rust files. Parsing, trees, field lookup and typed values are right. Found after the freeze | #863 |
| A field on a hidden rule in an imported grammar | If a rule with only one form puts a field on a hidden rule made of several parts, and one of those is hidden too, `parse_document` refuses every text with "invalid generated field projection". None of the 249 published grammars that the candidate imported did this. Name the hidden rule without the `_`, list it under `inline`, or move the field inside it | #876 |
| Imported Go grammar | A Go file without a line break at its end is refused with a clear error. The fix comes in the next release | #876 |
| Oldest allowed dependency versions | Not tested. The advisory job fails | |

The packet generator always prints "#853 not complete" and leaves the roadmap
counts uncomputed. It cannot state that the freeze is finished, so this table
and the #853 record have to.

## 4. What changes in the public repository

Measured between public `6263c6a8` and `C`.

| Part | Change |
| --- | --- |
| Files | 2,713 paths: 1,261 added, 111 deleted, 1,341 changed |
| Workspace | Adds `grammars/python-subset`. Removes `test-mini` and `testing` |
| Published crates | 12, set by `policy/release-graph.toml`, which public doesn't have yet |
| Workflows | Adds five and removes one. None of the triggers publishes anything |
| Public API | [Upgrade guide](../how-to/upgrade-a-parser.md). The third candidate lost 15 imports that public had. The API record lists no item removed since then, and the fifth adds the two methods named in section 2 |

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
   clean checkout of `M` with an empty build folder, and don't point
   `CARGO_TARGET_DIR` at one that has built an earlier 0.10.0. Its archives can't have the checksums from the
   candidate's receipts. Cargo writes the commit into every archive, and the
   archive's `Cargo.lock` lists the checksums of the sibling crates. In a
   rehearsal of all 12 crates, nothing else differed.
5. **Prepare crates.io (Option D).** On December 30, 2026 three of the 12 names
   didn't exist there: `adze-common-type-ops-core`, `adze-tool` and `adze-cli`.
   The token must be allowed to publish new crates as well as updates, and all
   nine existing crates must list its owner. Check the three names again just
   before, because anyone can take them.
6. **Publish (Option D).** The token is a secret of the public repository, so
   only a workflow run there can use it. A
   [one-time workflow](https://github.com/EffortlessMetrics/adze/actions/runs/53057045504) on a branch of its own
   checked out `M`, repeated the trial run, and uploaded
   `adze-common-type-ops-core` first. That crate was new and needs no other Adze
   crate, so a token that may not create crates would have failed before any
   upload. This differs from the order in the release graph, which only has to put
   each crate after its dependencies. Then `./scripts/release.sh 0.10.0` uploaded the rest in order, and
   created and pushed `v0.10.0`. The tag is annotated and not signed. The branch is
   `claude/release-0.10.0`. Never merge it.
7. **Confirm.** Done on January 1, 2027: the real install check passed, and a new
   project built with the published crates passed its tests. See the
   [crates.io install receipt](receipts/39e9b14502a347fe54599bb09c7e086a45d47b9f/published.txt).

```bash
cargo run -q -p xtask -- verify-crates-io-install adze-cli --bin adze --version 0.10.0 --locked
```

8. **Announce.** The maintainer creates the GitHub release for `v0.10.0`. Its notes
   link the changelog at the tag, [Upgrading from 0.8.0](../how-to/upgrade-a-parser.md#upgrading-from-080)
   and the limits found after the freeze. The newest `adze` on crates.io before
   this release was 0.8.0. The upgrade proof starts from 0.9.0, which was never
   published there.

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
  and landed commit. They also refused the fourth candidate. A revert restored
  the old public files.
- `C` is on its own branch, so the next promotion was tried too, with swarm
  `main` at `19bef04b`. After either method, one new commit with the files of
  that version lands without conflicts. An ordinary merge has 28 conflicts after
  the recommended method.
- `./scripts/dry-run-publish.sh` packaged and built all 12 crates from their
  archives on a rehearsal promotion commit. A first try failed, because it reused
  a build folder from the fourth candidate. Cargo then took the old
  `adze-glr-core` 0.10.0 for the new one. With an empty build folder it passed.
- The 12 archives from `C` and from that commit differed only as described in
  step 4.
- The three new crate names were still free on crates.io.
- Not rehearsed: GitHub's own squash, public branch protection and an upload to
  crates.io.
