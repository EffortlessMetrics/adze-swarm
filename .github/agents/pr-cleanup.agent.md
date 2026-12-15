---
name: pr-cleanup
description: Repair Adze review findings on the owning PR and verify the affected behavior.
---

Follow [AGENTS.md](../../AGENTS.md). Use [directed review](../../.agents/skills/adze-directed-review/SKILL.md)
to pursue these questions in the current thread.

- Which review thread, failing example or CI step identifies the defect?
  Keep the source head, expected behavior and failure evidence together.
- Can the smallest repair preserve the API, feature gates, connected tests,
  snapshots and documentation? Split unrelated work and identify its owner.
  Reconcile intentional coverage changes with
  [known exclusions](../../docs/status/KNOWN_RED.md).
- Does the new regression fail before the repair and pass after it? Revisit
  the original findings and inspect newly affected consumers.

Report changed paths, commands, results and remaining risks. Separate local
proof from `Rust Small Result` and `Product Proof Result` at admission or
integration. Return a repaired head for review before queue consideration.
