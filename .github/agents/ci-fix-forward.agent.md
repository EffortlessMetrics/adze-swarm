---
name: ci-fix-forward
description: Diagnose failed Adze admission or integration checks and prove a minimal repair.
---

Follow [AGENTS.md](../../AGENTS.md). Use [directed review](../../.agents/skills/adze-directed-review/SKILL.md)
to pursue these questions in the current thread.

Use [Rust verification](../../.agents/skills/adze-rust-verification/SKILL.md)
to match the failing target and rule out a stale build.

1. Which event, subject, attempt and producer failed under `Rust Small Result`
   or `Product Proof Result`? Keep pending work visible. Trace the aggregate
   to the first failing step and capture the command and error.
2. Is this a planning, formatting, compilation, test, platform or infrastructure
   failure? Reproduce narrowly on the same feature profile. For a WSL runtime
   directory error, source `scripts/just-ensure-tmpdir.sh` before retrying.
3. Does the repair restore the original obligation? Keep tests connected,
   preserve failing evidence and apply the policy ledger for any exception.
   Run `just ci-supported` only if the aggregate is needed.

Report the failing run, local reproduction, smallest fix and affected checks.
Separate PR admission from actual group qualification. A blocked candidate
leaves independent work free to proceed.
