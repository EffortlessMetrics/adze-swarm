---
name: adze-rust-verification
description: Choose Rust tests and lint targets for an Adze change. Diagnose a local and hosted disagreement, stale generated output or a profile-specific failure.
---

# Verify the Rust change that will ship

Follow [AGENTS.md](../../../AGENTS.md). Keep the current
[directed review](../adze-directed-review/SKILL.md) open. Ask one question
at a time and use the answer to choose the next check. The
[verification guide](../../../docs/reference/verification.md) has commands.

1. **Which code ran?** Match the source tree, manifest, build directory,
   target triple, features, profile and flags. If a compiler cannot find a
   field visible in source, inspect the producer crate's path and artifact.
   Repeat in a fresh target directory specific to this worktree. Preserve
   the original failure and other workers' builds. For a saved result,
   [check which workspace ran the proof](../../../docs/reference/verification.md#retain-a-proof-from-the-right-checkout)
   and [which raw log the reader checks](../../../docs/reference/verification.md#move-a-saved-proof).
2. **Which target exposes the difference?** A library check can miss a
   unit-test helper. An optimized consumer can expose warnings suppressed
   in the workspace. Run the affected package's all-target lint or replay
   the actual supported selection when the failure depends on unification.
   Check the native OS when testing process cleanup.
3. **Would the old output also pass?** Exercise generated code in a caller.
   Change one accepted input, break and repair the grammar, then verify
   values, spans and the loaded artifact. For a refusal, check the reason
   and the nearest accepted input. Inspect how the failure propagates
   through the typed API, document and CLI where applicable.
4. **What did the check establish?** Verify the named tests executed and
   preserve the first failure, command, actual counts, ignored cases, exit
   and repaired revision. If Cargo ran zero tests, inspect the executable's
   [feature and ignore conditions](../../../docs/reference/verification.md#check-the-selected-tests).
   For a package-wide support command, [select its group and check its logs](../../../docs/reference/verification.md#run-package-wide-support-checks).
   If two suites have equal counts, check that they ran different tests.
   A noisy timing result needs its workload and repetition history. Do not
   convert repeated attempts into extra tests.

Return the finding, the narrow repair and the remaining evidence to the
same thread. If the fix changes a package or install claim, continue with
[release evidence](../adze-release-evidence/SKILL.md).
