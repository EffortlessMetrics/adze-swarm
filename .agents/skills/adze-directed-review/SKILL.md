---
name: adze-directed-review
description: Review an Adze change, PR, repair or landing receipt by asking successive evidence-based questions in the same thread. Choose relevant grammar, runtime, developer experience, release or queue questions.
---

# Directed review for Adze

Keep the reviewer in the **same active thread**. Ask one concrete question,
inspect the evidence, record the short answer, then aim the next question at
what that answer leaves uncertain. A caller can send each question as a
follow-up to the same reviewer. When working alone, run the sequence yourself.
Other skills can supply questions without restarting the review. Ask the user
only for a genuinely missing decision. Report the findings and evidence.

## Start with the change

1. **What am I reviewing?** Read [AGENTS.md](../../../AGENTS.md), the owning
   issue, accepted spec or ADR, diff, current review threads and prior findings.
   Pin the repository, base, exact source head H and any uncommitted delta.
   Identify the affected caller and which files or interfaces other work owns.
   For a [behavior slice](../../../docs/reference/SPEC_SYSTEM.md#scope-a-change-with-an-implementation-slice),
   which requirement and generation does it implement? Run
   `scripts/spec-system.sh explain '<qualified-id>'`. Compare the returned
   paths to the diff. Does a second change own or share an affected path?
   Which combined test would reveal a conflict? What still lacks execution
   evidence even if the graph is clean?
2. **What would that caller observe before and after?** Give a small input,
   expected output and a nearby case that must stay unchanged. Derive these
   facts independently of the implementation, snapshots and PR description.
3. **Where could the change still be wrong?** Trace that input from producer
   to consumer. Choose relevant questions below, one at a time. Follow a
   surprising answer across boundaries. Skip unrelated sections.

## Choose questions to pursue

Keep the same reviewer and carry the current input and finding into whichever
guide helps answer the next question. Use
[Rust verification](../adze-rust-verification/SKILL.md) for test selection,
generated artifacts or a local and hosted disagreement. Use
[release evidence](../adze-release-evidence/SKILL.md) for package journeys.
Return here with the observation. Neither guide starts a new review.

### Grammar, generation and runtime

- Which declared start, token boundary, precedence, nullable rule or GLR
  alternative should win? What happens with a competing match, extra or EOF?
- Does the rule survive expansion, IR, table compression and the generated
  runtime? Do ABI offsets, lengths and ownership still hold at the boundary?
- Can the actual generator and a consumer reproduce the result? Check the
  default and explicitly fallible paths when they generate different code.
  Test width and depth separately. Include conversion, refusal and drop on
  the smallest reproducing stack.
- Which typed value, selected node, field and UTF-8 byte range should exist?
  Does `AdzeDocument` preserve those facts in diagnostics, queries and JSON?
  Can a complete parse still fail conversion? Can malformed input look valid?

### Developer experience

- Can a new user follow the documented command in a clean directory? Which
  executable, manifest, Cargo configuration and features actually run?
- After a grammar edit, does the result change? On an invalid edit, do the
  exit code, diagnostic location and recovery advice agree? Can stale output,
  a preinstalled tool or a workspace dependency conceal failure?
- Are offsets measured in bytes, characters or terminal cells? Try a wide
  character before the error, a combining mark within it and EOF after CRLF.
  Check the rendered marker independently of the stored range.

### Packages and release

- Which [package boundary](../../../docs/specs/ADZE-SPEC-0001-package-surface-boundary.md)
  and [support tier](../../../docs/status/SUPPORT_TIERS.md) cover the claim?
  Did the tested candidate use source, packaged archives or an installed CLI?
  Do commit, dependency graph, checksums and native platform receipts agree?
- What does [#325](https://github.com/EffortlessMetrics/adze-swarm/issues/325)
  actually authorize? Keep local registry results separate from crates.io.
  Review alone grants no promotion, signing, token use or publishing authority.

### Test evidence and queue

- Would the regression fail before the fix? Does a negative control still
  fail for the right reason? Check actual test IDs, features, filters,
  selected/executed/ignored counts and process exit. Look for disconnected
  modules, weakened assertions, changed snapshots and hidden retries.
- Which parts of another accepted change share this path? Compare the
  [combined result](../../../docs/reference/verification.md#review-combined-changes)
  to each parent. For example, if both inserted a Windows command, try
  dropping each one separately. Does the corresponding guard fail?
- For a landing review, which event, App, subject and latest attempt produced
  each required result? Did the actual group include H under still-valid
  authorization? Follow [the operating model](../../../docs/reference/adze-swarm-operating-model.md)
  to distinguish PR admission, integration G and landed M. A plan, skipped
  job or explicit no-work decision proves no test execution.

## Follow through in the same thread

For [#1473](https://github.com/EffortlessMetrics/adze-swarm/issues/1473),
ask “Which values and byte spans does `repetitions::grammar3` produce for
`1, 2`?” Given `1` at `0..1` and `2` at `3..4`, ask “Why would child validation
reject a complete document?” If the schema counts a hidden token, ask “Which
named child must still be required?” In the separate `item → num` fixture,
replace `num` with `+` and check for `MissingRequiredChild`. Then ask “If a
hidden token is explicitly bound to a field, do the ABI and node-types JSON
agree on its named flag?”

Return findings first, ordered by impact. For each give location, trigger,
expected and observed behavior, smallest repair and how to verify it. Separate
observations from reported claims and unverified risks. If clean, name the
surfaces checked, evidence and limits. Include exact commands, source, build
profile, exit status and counts for executed tests.

On repair, revisit each finding against the new diff in this thread. Ask what
the fix could break, rerun affected checks and retain unresolved findings with
an owner. Recheck H before disposition. A changed head, material finding or
revocation invalidates landing eligibility. Review does not itself authorize
posting, queueing or merging.
